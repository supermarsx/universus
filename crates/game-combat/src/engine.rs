//! The fight itself, on anonymous groups of identical units.
//!
//! # Method
//!
//! A *group* is one unit type of one combatant. A round has two steps.
//!
//! 1. **Count the shots.** For each shooting group, the number of shots landing
//!    on each enemy group is drawn directly instead of looping over shooters.
//!    Targets are uniform over the enemy units standing at the start of the
//!    round, so each shot picks group `t` with probability `n_t / n`, and ends
//!    its shooter's turn with probability `1 / rapid_fire(t)`. The number of
//!    shots until every shooter has stopped, and the split of stopping and
//!    continuing shots over the groups, follow from binomial draws. This is the
//!    same distribution as firing one unit at a time. (Counts of more than
//!    16,384 coin flips come from a normal distribution, see `rng`.)
//! 2. **Apply them.** Each shot strikes a uniformly chosen unit of its target
//!    group, whose own shield and hull are tracked. The shots on a group land in
//!    random order, whoever fired them: see `Mixed`.
//!
//! Both sides' shots are counted before any is applied, which makes fire
//! simultaneous.
//!
//! # Very large battles
//!
//! Memory and time are capped by `Limits`. When a side has more units than the
//! cap, each group is represented by a random sample. A sample of `s` out of
//! `n` units receives `s / n` of the group's shots, so each sampled unit is hit
//! exactly as often as a real one, and the surviving fraction carries over to
//! the group. Small groups are always kept whole, and samples are enlarged
//! again as a side shrinks, up to tracking every unit once they all fit.
//! Sampling error is at most about `1 / sqrt(s)` of a group.

use std::collections::BTreeMap;

use crate::rng::BattleRng;

/// Largest side whose units are all tracked individually.
pub const EXACT_UNITS_PER_SIDE: u64 = 1 << 21;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    /// Units tracked per side.
    pub(crate) tracked_units: u64,
    /// Estimated shots applied per side and round.
    pub(crate) applied_shots: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            tracked_units: EXACT_UNITS_PER_SIDE,
            applied_shots: 1 << 25,
        }
    }
}

/// Never sample a group below this many units to save time.
const MIN_SAMPLE: u64 = 256;

/// Identical units. Strengths are in thousandths of a point.
#[derive(Debug, Clone)]
pub(crate) struct Group {
    pub(crate) count: u64,
    pub(crate) weapon: u64,
    pub(crate) shield: u64,
    pub(crate) hull: u64,
    /// Rapid fire against each enemy group; 1 means none.
    pub(crate) rapid_fire: Vec<u64>,
}

/// What one side had and did in a round.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SideLog {
    /// Units per group at the start of the round.
    pub(crate) counts: Vec<u64>,
    /// Remaining hull per group at the start of the round.
    pub(crate) hulls: Vec<u128>,
    pub(crate) shots: u64,
    /// Weapon strength fired, bounced shots included.
    pub(crate) fired: u128,
    /// Damage this side's shields took.
    pub(crate) absorbed: u128,
    pub(crate) lost: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Fight {
    /// `(attackers, defenders)` per round.
    pub(crate) rounds: Vec<(SideLog, SideLog)>,
    pub(crate) attackers_left: Vec<u64>,
    pub(crate) defenders_left: Vec<u64>,
    /// Whether any group was represented by a sample.
    pub(crate) sampled: bool,
}

#[derive(Clone, Copy)]
struct Tracked {
    hull: u64,
    shield: u64,
}

/// Shots of several strengths, drawn one by one in random order: every order of
/// the individual shots is equally likely.
///
/// A complete binary tree over the strengths. Each node holds the shots left
/// below it, so one draw costs the depth of the tree and no memory per shot.
struct Mixed {
    weapons: Vec<u64>,
    /// Node 1 is the root, the children of `n` are `2n` and `2n + 1`, and the
    /// last `leaves` nodes belong to `weapons`.
    left: Vec<u64>,
    leaves: usize,
}

impl Mixed {
    fn new(shots: BTreeMap<u64, u64>) -> Self {
        let leaves = shots.len().next_power_of_two();
        let mut left = vec![0; 2 * leaves];
        for (slot, count) in left[leaves..].iter_mut().zip(shots.values()) {
            *slot = *count;
        }
        for node in (1..leaves).rev() {
            left[node] = left[2 * node] + left[2 * node + 1];
        }
        Self {
            weapons: shots.into_keys().collect(),
            left,
            leaves,
        }
    }

    /// Strength of the next shot, or `None` when all have landed.
    #[inline]
    fn next(&mut self, rng: &mut BattleRng) -> Option<u64> {
        let total = self.left[1];
        if total == 0 {
            return None;
        }
        self.left[1] -= 1;
        if self.leaves == 1 {
            return Some(self.weapons[0]);
        }
        let mut shot = rng.below(total);
        let mut node = 1;
        while node < self.leaves {
            node *= 2;
            let first = self.left[node];
            if shot >= first {
                shot -= first;
                node += 1;
            }
            self.left[node] -= 1;
        }
        Some(self.weapons[node - self.leaves])
    }
}

struct Force<'a> {
    stats: &'a Group,
    count: u64,
    /// Units tracked for this group: all of them, or a sample.
    tracked: Vec<Tracked>,
}

struct Side<'a> {
    forces: Vec<Force<'a>>,
    /// Whether a sample has ever stood for a group.
    sampled: bool,
}

impl<'a> Side<'a> {
    fn new(groups: &'a [Group]) -> Self {
        let forces = groups
            .iter()
            .map(|group| Force {
                stats: group,
                count: group.count,
                tracked: Vec::new(),
            })
            .collect();
        Self {
            forces,
            sampled: false,
        }
    }

    /// Track as many units as the limit allows: all of them if they fit. As a
    /// sampled side shrinks, its samples are enlarged again, so the last
    /// survivors, who decide the winner, are fought out one by one.
    fn track(&mut self, limits: &Limits, rng: &mut BattleRng) {
        let total = self.total();
        let groups = self.forces.iter().filter(|f| f.count > 0).count() as u64;
        for force in &mut self.forces {
            if force.count == 0 {
                continue;
            }
            let room = if total <= limits.tracked_units {
                force.count
            } else {
                // Half the room is shared evenly, half by size.
                let even = limits.tracked_units / 2 / groups;
                let by_size = u128::from(force.count) * u128::from(limits.tracked_units / 2)
                    / u128::from(total);
                force.count.min(even.max(by_size as u64).max(1))
            };
            force.enlarge(room as usize, rng);
            self.sampled |= !force.is_whole();
        }
    }

    fn total(&self) -> u64 {
        self.forces.iter().map(|force| force.count).sum()
    }

    fn counts(&self) -> Vec<u64> {
        self.forces.iter().map(|force| force.count).collect()
    }

    fn hulls(&self) -> Vec<u128> {
        self.forces
            .iter()
            .map(|force| {
                let tracked: u128 = force.tracked.iter().map(|u| u128::from(u.hull)).sum();
                if force.is_whole() {
                    tracked
                } else {
                    tracked * u128::from(force.count) / force.tracked.len() as u128
                }
            })
            .collect()
    }

    /// Shots of every group of this side on every enemy group.
    fn aim(&self, enemies: &[u64], rng: &mut BattleRng) -> Vec<Vec<u64>> {
        self.forces
            .iter()
            .map(|force| count_shots(force.count, &force.stats.rapid_fire, enemies, rng))
            .collect()
    }

    /// Apply one round of enemy fire and return the damage shields took.
    fn receive(
        &mut self,
        shooters: &[Group],
        shots: &[Vec<u64>],
        limits: &Limits,
        rng: &mut BattleRng,
    ) -> u128 {
        let volleys: Vec<Vec<(u64, u64)>> = self
            .forces
            .iter()
            .enumerate()
            .map(|(target, force)| {
                shooters
                    .iter()
                    .zip(shots)
                    .map(|(shooter, row)| (shooter.weapon, row[target]))
                    .filter(|(weapon, shots)| *shots > 0 && !bounces(*weapon, force.stats.shield))
                    .collect()
            })
            .collect();

        let work: u128 = self
            .forces
            .iter()
            .zip(&volleys)
            .map(|(force, volley)| force.work(volley))
            .sum();
        let budget = u128::from(limits.applied_shots);
        let mut absorbed = 0;
        for (force, volley) in self.forces.iter_mut().zip(&volleys) {
            if work > budget {
                let room = force.tracked.len() as u128 * budget / work;
                force.sample((room as u64).max(MIN_SAMPLE), rng);
                self.sampled |= !force.is_whole();
            }
            absorbed += force.receive(volley, rng);
        }
        absorbed
    }
}

impl Force<'_> {
    fn is_whole(&self) -> bool {
        self.tracked.len() as u64 == self.count
    }

    /// Upper estimate of the shots worth applying to this group.
    fn work(&self, volley: &[(u64, u64)]) -> u128 {
        let Some(weakest) = volley.iter().map(|(weapon, _)| *weapon).min() else {
            return 0;
        };
        if self.count == 0 {
            return 0;
        }
        let shots: u128 = volley.iter().map(|(_, shots)| u128::from(*shots)).sum();
        let units = self.tracked.len() as u128;
        let share = shots * units / u128::from(self.count) + 1;
        let to_kill = u128::from((self.stats.hull + self.stats.shield) / weakest + 1);
        // Shots are spread at random, so finishing off the last units takes a
        // logarithmic number of extra passes.
        share.min(units * (to_kill + u128::from(units.ilog2()) + 1))
    }

    /// Grow the sample to `size` by repeating its units: every one equally
    /// often, and a random selection for the remainder.
    fn enlarge(&mut self, size: usize, rng: &mut BattleRng) {
        if self.tracked.is_empty() {
            let whole = Tracked {
                hull: self.stats.hull,
                shield: self.stats.shield,
            };
            self.tracked = vec![whole; size];
            return;
        }
        let units = self.tracked.len();
        if size <= units {
            return;
        }
        self.tracked.reserve_exact(size - units);
        while self.tracked.len() + units <= size {
            self.tracked.extend_from_within(..units);
        }
        for index in 0..size - self.tracked.len() {
            let other = index + rng.below((units - index) as u64) as usize;
            self.tracked.swap(index, other);
            self.tracked.push(self.tracked[index]);
        }
    }

    /// Keep a random subset of the tracked units.
    fn sample(&mut self, size: u64, rng: &mut BattleRng) {
        let units = self.tracked.len() as u64;
        if size >= units {
            return;
        }
        for index in 0..size {
            let other = index + rng.below(units - index);
            self.tracked.swap(index as usize, other as usize);
        }
        self.tracked.truncate(size as usize);
    }

    fn receive(&mut self, volley: &[(u64, u64)], rng: &mut BattleRng) -> u128 {
        let units = self.tracked.len() as u64;
        if units == 0 || volley.is_empty() {
            return 0;
        }
        // A single firing group needs no ordering tree. Mixed::next also
        // consumes no ordering draws in this case, preserving seeded battles.
        if let &[(weapon, shots)] = volley {
            let mut left = rng.scale(shots, units, self.count);
            return self.apply_shots(rng, |_| {
                left = left.checked_sub(1)?;
                Some(weapon)
            });
        }
        let mut incoming = BTreeMap::new();
        for (weapon, shots) in volley {
            *incoming.entry(*weapon).or_default() += rng.scale(*shots, units, self.count);
        }
        let mut incoming = Mixed::new(incoming);
        self.apply_shots(rng, |rng| incoming.next(rng))
    }

    fn apply_shots(
        &mut self,
        rng: &mut BattleRng,
        mut next: impl FnMut(&mut BattleRng) -> Option<u64>,
    ) -> u128 {
        let units = self.tracked.len() as u64;
        let full_hull = self.stats.hull;
        // For integer hulls, h < ceil(7H / 10) is exactly 10h < 7H.
        let danger = (u128::from(full_hull) * 7).div_ceil(10) as u64;
        let mut standing = units;
        let mut absorbed = 0_u128;
        while let Some(weapon) = next(rng) {
            let unit = &mut self.tracked[rng.below(units) as usize];
            if unit.hull == 0 {
                continue;
            }
            let blocked = weapon.min(unit.shield);
            unit.shield -= blocked;
            absorbed += u128::from(blocked);
            unit.hull = unit.hull.saturating_sub(weapon - blocked);
            // Also true for a hull of zero.
            if unit.hull < danger && rng.below(full_hull) >= unit.hull {
                unit.hull = 0;
                standing -= 1;
                if standing == 0 {
                    break;
                }
            }
        }
        absorbed = absorbed * u128::from(self.count) / u128::from(units);

        self.tracked.retain(|unit| unit.hull > 0);
        let full_shield = self.stats.shield;
        for unit in &mut self.tracked {
            unit.shield = full_shield;
        }
        self.count = if standing == 0 {
            0
        } else {
            // At least one real unit per tracked one, since count >= units.
            rng.scale(self.count, standing, units)
        };
        absorbed
    }
}

/// A shot below 1% of the full shield does nothing.
fn bounces(weapon: u64, full_shield: u64) -> bool {
    weapon == 0 || u128::from(weapon) * 100 < u128::from(full_shield)
}

fn gcd(a: u128, b: u128) -> u128 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// Shots `shooters` identical units land on each enemy group in one round.
fn count_shots(
    shooters: u64,
    rapid_fire: &[u64],
    enemies: &[u64],
    rng: &mut BattleRng,
) -> Vec<u64> {
    if shooters == 0 {
        return vec![0; enemies.len()];
    }
    // Without rapid fire the stopping weights are just the enemy counts.
    // Neither the guaranteed stop nor a sole target needs a random draw.
    if rapid_fire.iter().all(|&value| value <= 1) {
        if enemies.len() == 1 && enemies[0] > 0 {
            return vec![shooters];
        }
        let weights: Vec<_> = enemies.iter().copied().map(u128::from).collect();
        return rng.multinomial(shooters, &weights);
    }
    // Weights over a common denominator keep every probability exact.
    let common = rapid_fire.iter().fold(1_u128, |common, value| {
        let value = u128::from((*value).max(1));
        common / gcd(common, value) * value
    });
    let stopping: Vec<u128> = enemies
        .iter()
        .zip(rapid_fire)
        .map(|(count, value)| u128::from(*count) * (common / u128::from((*value).max(1))))
        .collect();
    let continuing: Vec<u128> = enemies
        .iter()
        .zip(&stopping)
        .map(|(count, stop)| u128::from(*count) * common - stop)
        .collect();
    let stop_weight: u128 = stopping.iter().sum();
    let weight: u128 = stop_weight + continuing.iter().sum::<u128>();

    // Everybody still firing fires once per pass; those whose shot does not
    // earn another drop out.
    let mut firing = shooters;
    let mut extra = 0_u64;
    while firing > 0 {
        let stopped = rng.binomial(firing, stop_weight, weight);
        firing -= stopped;
        extra += firing;
    }
    let mut shots = rng.multinomial(shooters, &stopping);
    if extra > 0 {
        for (total, more) in shots.iter_mut().zip(rng.multinomial(extra, &continuing)) {
            *total += more;
        }
    }
    shots
}

fn fired(groups: &[Group], shots: &[Vec<u64>]) -> (u64, u128) {
    groups
        .iter()
        .zip(shots)
        .fold((0, 0), |(count, strength), (group, row)| {
            let shots: u64 = row.iter().sum();
            (
                count + shots,
                strength + u128::from(shots) * u128::from(group.weapon),
            )
        })
}

pub(crate) fn fight(
    attackers: &[Group],
    defenders: &[Group],
    max_rounds: u32,
    limits: &Limits,
    rng: &mut BattleRng,
) -> Fight {
    let mut attack = Side::new(attackers);
    let mut defence = Side::new(defenders);
    let mut rounds = Vec::new();

    for _ in 0..max_rounds {
        let (attack_total, defence_total) = (attack.total(), defence.total());
        if attack_total == 0 || defence_total == 0 {
            break;
        }
        attack.track(limits, rng);
        defence.track(limits, rng);
        let (attack_counts, defence_counts) = (attack.counts(), defence.counts());
        let (attack_hulls, defence_hulls) = (attack.hulls(), defence.hulls());

        let attack_shots = attack.aim(&defence_counts, rng);
        let defence_shots = defence.aim(&attack_counts, rng);
        let defence_absorbed = defence.receive(attackers, &attack_shots, limits, rng);
        let attack_absorbed = attack.receive(defenders, &defence_shots, limits, rng);

        let (shots, strength) = fired(attackers, &attack_shots);
        let attack_log = SideLog {
            counts: attack_counts,
            hulls: attack_hulls,
            shots,
            fired: strength,
            absorbed: attack_absorbed,
            lost: attack_total - attack.total(),
        };
        let (shots, strength) = fired(defenders, &defence_shots);
        let defence_log = SideLog {
            counts: defence_counts,
            hulls: defence_hulls,
            shots,
            fired: strength,
            absorbed: defence_absorbed,
            lost: defence_total - defence.total(),
        };
        rounds.push((attack_log, defence_log));
    }

    Fight {
        rounds,
        attackers_left: attack.counts(),
        defenders_left: defence.counts(),
        sampled: attack.sampled || defence.sampled,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_rapid_fire_draws_only_the_target_split() {
        for enemies in [vec![17], vec![0, 7, 3, 10], vec![12, 0]] {
            let weights: Vec<_> = enemies.iter().copied().map(u128::from).collect();
            let mut rng = BattleRng::from_seed(&[34; 32]);
            let mut reference = rng.clone();
            for shooters in [0, 1, 100, 200_000] {
                assert_eq!(
                    count_shots(shooters, &vec![1; enemies.len()], &enemies, &mut rng),
                    reference.multinomial(shooters, &weights)
                );
                assert_eq!(rng.next_u64(), reference.next_u64());
            }
        }
    }

    #[test]
    fn one_volley_matches_split_fire_and_leaves_the_same_random_stream() {
        let groups = [Group {
            count: 100,
            weapon: 10,
            shield: 7,
            hull: 30,
            rapid_fire: vec![1],
        }];
        for shots in [2, 50, 180, 4000] {
            let mut a = Side::new(&groups);
            let mut b = Side::new(&groups);
            let mut rng = BattleRng::from_seed(&[7; 32]);
            let mut reference = rng.clone();
            a.track(&Limits::default(), &mut rng);
            b.track(&Limits::default(), &mut reference);
            assert_eq!(
                a.forces[0].receive(&[(17, shots)], &mut rng),
                b.forces[0].receive(&[(17, 1), (17, shots - 1)], &mut reference)
            );
            assert_eq!(a.counts(), b.counts());
            assert_eq!(a.hulls(), b.hulls());
            assert_eq!(rng.next_u64(), reference.next_u64());
        }
    }

    #[test]
    fn mixed_shots_land_in_random_order_and_all_of_them() {
        const DRAWS: usize = 20_000;
        let shots = BTreeMap::from([(10, 1), (20, 2), (30, 3)]);
        let mut rng = BattleRng::from_seed(&[9; 32]);
        // How often each strength came at each of the six places.
        let mut seen = [[0_usize; 3]; 6];
        for _ in 0..DRAWS {
            let mut mixed = Mixed::new(shots.clone());
            let mut landed = BTreeMap::new();
            for place in &mut seen {
                let weapon = mixed.next(&mut rng).unwrap();
                place[weapon as usize / 10 - 1] += 1;
                *landed.entry(weapon).or_default() += 1;
            }
            assert_eq!(mixed.next(&mut rng), None);
            assert_eq!(landed, shots);
        }
        for place in seen {
            for (count, share) in place.into_iter().zip(1..) {
                let expected = (DRAWS * share / 6) as f64;
                // Five standard deviations of the widest case.
                assert!(
                    (count as f64 - expected).abs() < 5.0 * 71.0,
                    "{count} instead of {expected}"
                );
            }
        }
        assert_eq!(Mixed::new(BTreeMap::new()).next(&mut rng), None);
    }
}
