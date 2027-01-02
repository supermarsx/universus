//! Prices are per thousand of the reference exchange value. Outstanding
//! asks can move quotes, but only completed sales can establish a trend.
use crate::{PairHistory, World, WORTH};

pub(crate) fn pressure(history: &PairHistory) -> i64 {
    // Smooth small markets so a single tiny reverse listing cannot signal a shortage.
    let demand = history.demand.max(0) as i128;
    let supply = history.supply.max(0) as i128;
    ((demand - supply) * 55 / (demand + supply + 100_000)) as i64
}

pub(crate) fn signal(history: &PairHistory) -> i64 {
    let spot = history.recent_price_milli.unwrap_or(1000).clamp(800, 1300);
    let confidence = history.recent_trades.clamp(0, 12);
    let trend = history
        .previous_price_milli
        .map(|old| (spot - old.clamp(800, 1300)).clamp(-100, 100))
        .unwrap_or(0)
        * history.previous_trades.clamp(0, 6)
        / 6;
    let cleared = ((spot - 1000) * 2 + trend) * confidence / 36;
    // Successful sales support a higher margin. Expiries are stronger
    // evidence than withdrawals. Prior observations decay out of the window.
    let wins = history.own_sales.clamp(0, 100);
    let losses = history.own_expired.clamp(0, 100) * 2 + history.own_cancelled.clamp(0, 100);
    let learned = (wins - losses) * 45 / (wins + losses + 4);
    (cleared + pressure(history) + learned).clamp(-140, 220)
}

pub(crate) struct Quote {
    pub gives: usize,
    pub wants: usize,
    pub lot: i64,
    pub fee: i64,
    pub fuel: i64,
    pub age: i64,
    pub urgent: bool,
    pub aggressive: bool,
}

impl Quote {
    /// Round the minimum up and the permitted maximum down. A trader
    /// should skip an uneconomic route, not sell below its cost.
    pub fn price(&self, world: &World) -> Option<i64> {
        let Self {
            gives,
            wants,
            lot,
            fee,
            fuel,
            age,
            urgent,
            aggressive,
        } = *self;
        if lot <= 0 || fuel < 0 || fee < 0 {
            return None;
        }
        let history = world.market_history.get(&(gives, wants));
        let ceiling = history
            .map(|h| h.ratio_factor_milli)
            .filter(|v| *v >= 1000)
            .unwrap_or(2000)
            .min(1250);
        let value = i128::from(lot) * i128::from(WORTH[gives]);
        let cost = value
            + i128::from(fee) * i128::from(WORTH[gives])
            + i128::from(fuel) * i128::from(WORTH[2]);
        let unit = i128::from(WORTH[wants]);
        let floor = (cost + unit - 1) / unit;
        let max = (value * i128::from(ceiling) / (1000 * unit)).min(1_000_000_000_000);
        if floor > max {
            return None;
        }
        let best = world
            .market
            .iter()
            .filter(|o| {
                o.gives == gives && o.wants == wants && o.gives_amount > 0 && o.wants_amount > 0
            })
            .map(|o| {
                (i128::from(o.wants_amount) * unit * 1000
                    / (i128::from(o.gives_amount) * i128::from(WORTH[gives])))
                .min(1250) as i64
            })
            .min();
        let change = history.map_or(0, signal);
        let competition = best
            .or_else(|| history.and_then(|h| h.ask_milli))
            .map(|p| p.clamp(900, 1250));
        let discount = if aggressive { 15 } else { 6 };
        // Measure the premium above break-even, not above the raw reference.
        // Otherwise a 10% listing fee swallows the entire competitive spread.
        let break_even = ((cost * 1000 + value - 1) / value) as i64;
        let margin = match competition {
            Some(ask) => {
                (ask - break_even - discount).min(65 + change.max(0) / 2) + change.min(0) / 3
            }
            None if history.is_some() => change + if aggressive { 22 } else { 35 },
            None => 0,
        };
        let markdown = (age.max(0) / 1800).min(12) * if aggressive { 9 } else { 5 };
        let rate = if urgent {
            1000
        } else {
            (break_even + margin - markdown).clamp(1000, ceiling)
        };
        Some((value * i128::from(rate) / (1000 * unit)).clamp(floor, max) as i64)
    }
}
