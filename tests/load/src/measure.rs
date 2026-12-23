//! How long answers took and what they were.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};

#[derive(Default)]
struct Kind {
    micros: Vec<u32>,
    done: u64,
    /// The game said no, as it should to many things that are tried.
    refused: BTreeMap<String, u64>,
    failed: BTreeMap<String, u64>,
    no_answer: u64,
    /// Why there was no answer, as far as the client could tell.
    lost: BTreeMap<String, u64>,
}

#[derive(Default)]
pub struct Measurements {
    kinds: Mutex<BTreeMap<&'static str, Kind>>,
}

/// The value below which this share of the sorted values lies.
pub fn share(sorted: &[u32], part: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let place = ((sorted.len() as f64 * part).ceil() as usize).clamp(1, sorted.len());
    f64::from(sorted[place - 1]) / 1000.0
}

fn spread(values: &mut [u32]) -> Value {
    values.sort_unstable();
    json!({
        "p50": share(values, 0.50),
        "p95": share(values, 0.95),
        "p99": share(values, 0.99),
        "max": share(values, 1.0),
    })
}

impl Measurements {
    /// `status` 0 stands for a connection that broke or a request without an answer.
    pub fn note(&self, kind: &'static str, status: u16, took: Duration, body: &Value) {
        let mut kinds = self.kinds.lock().unwrap();
        let entry = kinds.entry(kind).or_default();
        if status == 0 {
            entry.no_answer += 1;
            let reason = body["error"].as_str().unwrap_or("unknown").to_string();
            *entry.lost.entry(reason).or_default() += 1;
            return;
        }
        entry
            .micros
            .push(u32::try_from(took.as_micros()).unwrap_or(u32::MAX));
        let reason = || {
            let text = body["code"]
                .as_str()
                .or_else(|| body["error"].as_str())
                .unwrap_or("");
            // Amounts and ids differ each time.
            let text: String = text
                .chars()
                .filter(|c| !c.is_ascii_digit())
                .take(90)
                .collect();
            format!("{status} {text}")
        };
        match status {
            200..=299 => entry.done += 1,
            500..=599 => *entry.failed.entry(reason()).or_default() += 1,
            _ => *entry.refused.entry(reason()).or_default() += 1,
        }
    }

    pub fn total(&self) -> u64 {
        let kinds = self.kinds.lock().unwrap();
        kinds
            .values()
            .map(|kind| kind.micros.len() as u64 + kind.no_answer)
            .sum()
    }

    pub fn failures(&self) -> u64 {
        let kinds = self.kinds.lock().unwrap();
        kinds.values().flat_map(|kind| kind.failed.values()).sum()
    }

    pub fn report(&self) -> Value {
        let mut kinds = self.kinds.lock().unwrap();
        let mut all = Vec::new();
        let mut shown = BTreeMap::new();
        for (name, kind) in kinds.iter_mut() {
            all.extend_from_slice(&kind.micros);
            shown.insert(
                *name,
                json!({
                    "requests": kind.micros.len() as u64 + kind.no_answer,
                    "done": kind.done,
                    "refused": kind.refused,
                    "failed": kind.failed,
                    "noAnswer": kind.no_answer,
                    "noAnswerBecause": kind.lost,
                    "milliseconds": spread(&mut kind.micros),
                }),
            );
        }
        json!({ "all": spread(&mut all), "kinds": shown })
    }
}

#[cfg(test)]
mod tests {
    use super::share;

    #[test]
    fn a_share_is_the_value_that_so_many_do_not_exceed() {
        let values: Vec<u32> = (1..=100).map(|value| value * 1000).collect();
        assert_eq!(share(&values, 0.5), 50.0);
        assert_eq!(share(&values, 0.99), 99.0);
        assert_eq!(share(&values, 1.0), 100.0);
        assert_eq!(share(&values[..1], 0.99), 1.0);
        assert_eq!(share(&[], 0.5), 0.0);
    }
}
