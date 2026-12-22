//! Whose resources somebody takes out of an alliance treasury.

use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Movement {
    Deposit,
    /// Also a share of what is left when an alliance ends.
    Withdrawal,
    /// A withdrawal that was not collected.
    Refund,
}

/// One line of the ledger. `None` is a player who is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LedgerLine {
    pub at: i64,
    pub player: Option<i32>,
    pub movement: Movement,
    pub amounts: [i64; 3],
    /// The stock afterwards.
    pub after: [i64; 3],
}

/// What one member paid in and another took out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Passage {
    pub at: i64,
    pub from: i32,
    pub to: i32,
    pub value: i64,
}

/// Follows the lines of one treasury, the oldest first. A member takes back
/// their own deposits before those of others, and of the others from everybody
/// in proportion. Stock from before the first line belongs to nobody known.
pub fn passages(lines: &[LedgerLine], prices: [i64; 3]) -> Vec<Passage> {
    let mut lines = lines.to_vec();
    for index in 0..lines.len() {
        if lines[index].movement == Movement::Refund {
            undo_withdrawal(&mut lines, index);
        }
    }
    let mut pools: [BTreeMap<Option<i32>, f64>; 3] = Default::default();
    let mut found = Vec::new();
    for line in &lines {
        let mut from_whom: BTreeMap<i32, f64> = BTreeMap::new();
        for (kind, pool) in pools.iter_mut().enumerate() {
            let amount = line.amounts[kind] as f64;
            if line.movement == Movement::Deposit {
                let unknown = line.after[kind] as f64 - amount - pool.values().sum::<f64>();
                if unknown > 0.0 {
                    *pool.entry(None).or_default() += unknown;
                }
                *pool.entry(line.player).or_default() += amount;
                continue;
            }
            if line.movement == Movement::Refund {
                continue;
            }
            let unknown = line.after[kind] as f64 + amount - pool.values().sum::<f64>();
            if unknown > 0.0 {
                *pool.entry(None).or_default() += unknown;
            }
            let own = pool.get(&line.player).copied().unwrap_or_default();
            let own_part = own.min(amount);
            if own > 0.0 {
                pool.insert(line.player, own - own_part);
            }
            let total: f64 = pool
                .iter()
                .filter(|(owner, _)| **owner != line.player)
                .map(|(_, stock)| stock)
                .sum();
            let share = ((amount - own_part) / total.max(1.0)).clamp(0.0, 1.0);
            for (owner, stock) in pool.iter_mut() {
                if *owner == line.player {
                    continue;
                }
                let part = *stock * share;
                *stock -= part;
                if let Some(owner) = owner {
                    *from_whom.entry(*owner).or_default() += part * prices[kind] as f64;
                }
            }
        }
        let Some(to) = line.player else { continue };
        for (from, value) in from_whom {
            if value >= 1.0 {
                found.push(Passage {
                    at: line.at,
                    from,
                    to,
                    value: value as i64,
                });
            }
        }
    }
    found
}

/// The latest withdrawals of the same player are the ones that failed. The lines
/// in between show a lower stock than there is without the withdrawal.
fn undo_withdrawal(lines: &mut [LedgerLine], refund: usize) {
    let mut left = lines[refund].amounts;
    for index in (0..refund).rev() {
        if lines[index].movement != Movement::Withdrawal
            || lines[index].player != lines[refund].player
        {
            continue;
        }
        let mut undone = [0; 3];
        for kind in 0..3 {
            undone[kind] = left[kind].min(lines[index].amounts[kind]);
            left[kind] -= undone[kind];
            lines[index].amounts[kind] -= undone[kind];
        }
        for line in &mut lines[index..refund] {
            for (after, undone) in line.after.iter_mut().zip(undone) {
                *after += undone;
            }
        }
        if left == [0; 3] {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Movement::{Deposit, Refund, Withdrawal};

    /// Metal only, with the stock that results.
    fn ledger(start: i64, steps: &[(i32, Movement, i64)]) -> Vec<LedgerLine> {
        let mut stock = start;
        steps
            .iter()
            .enumerate()
            .map(|(at, (player, movement, metal))| {
                stock += if *movement == Withdrawal {
                    -metal
                } else {
                    *metal
                };
                LedgerLine {
                    at: at as i64,
                    player: Some(*player),
                    movement: *movement,
                    amounts: [*metal, 0, 0],
                    after: [stock, 0, 0],
                }
            })
            .collect()
    }

    fn sums(lines: &[LedgerLine]) -> Vec<(i32, i32, i64)> {
        passages(lines, [2, 3, 4])
            .iter()
            .map(|passage| (passage.from, passage.to, passage.value))
            .collect()
    }

    #[test]
    fn a_deposit_reaches_another_member_by_withdrawal() {
        let lines = ledger(0, &[(1, Deposit, 1_000), (2, Withdrawal, 600)]);
        assert_eq!(sums(&lines), [(1, 2, 1_200)]);
    }

    #[test]
    fn own_deposits_come_back_first_and_the_rest_from_all_in_proportion() {
        let lines = ledger(
            0,
            &[
                (1, Deposit, 300),
                (2, Deposit, 500),
                (3, Deposit, 100),
                (2, Withdrawal, 700),
            ],
        );
        assert_eq!(sums(&lines), [(1, 2, 300), (3, 2, 100)]);
        let own = ledger(
            0,
            &[(2, Deposit, 500), (1, Deposit, 9), (2, Withdrawal, 500)],
        );
        assert_eq!(sums(&own), []);
    }

    #[test]
    fn stock_from_before_belongs_to_nobody_known() {
        let lines = ledger(900, &[(1, Deposit, 100), (2, Withdrawal, 500)]);
        assert_eq!(sums(&lines), [(1, 2, 100)]);
        assert_eq!(sums(&ledger(900, &[(2, Withdrawal, 500)])), []);
    }

    #[test]
    fn what_was_not_collected_did_not_reach_anybody() {
        let lines = ledger(
            0,
            &[
                (1, Deposit, 1_000),
                (2, Withdrawal, 800),
                (3, Withdrawal, 200),
                (2, Refund, 800),
            ],
        );
        assert_eq!(sums(&lines), [(1, 3, 400)]);
    }
}
