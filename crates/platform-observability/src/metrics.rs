//! Figures for Prometheus.
//!
//! A metric is a `static`. It appears in the output once it has a value:
//!
//! ```
//! use platform_observability::metrics::Counter;
//! static NOTICES: Counter = Counter::new(
//!     "universus_example_notices_total",
//!     "Notices that arrived",
//!     &["result"],
//! );
//! NOTICES.add(&["accepted"], 1);
//! ```
//!
//! Names start with `universus_`, end with their unit, and counters with
//! `_total`. Which service a figure comes from is told by the `job` that
//! Prometheus adds, so no metric has a label for it.
//!
//! A label holds one of few values that the code knows: a kind, a state, the
//! pattern of a route. Never a name, an address, a number of an account, a path
//! as it was asked for, or a text of an error. As a last guard, a metric takes at
//! most [`MAX_SERIES`] combinations and counts the rest as `other`.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError, RwLock};

/// The gateway has some 350 routes, each with a few methods and answers.
pub const MAX_SERIES: usize = 2_000;
const MAX_LABEL: usize = 100;
/// Seconds. Anything above five is an outage for whoever waits.
const BOUNDS: [f64; 9] = [0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 5.0];
/// Between the values of a key. No label contains it, see [`safe`].
const SEPARATOR: char = '\u{1f}';

static REGISTERED: Mutex<Vec<&'static dyn Render>> = Mutex::new(Vec::new());
static OVERFLOWED: AtomicU64 = AtomicU64::new(0);

trait Render: Sync {
    fn name(&self) -> &'static str;
    fn render(&self, out: &mut String);
}

/// The values of one metric by their labels.
struct Family<V: 'static> {
    name: &'static str,
    help: &'static str,
    labels: &'static [&'static str],
    values: RwLock<BTreeMap<String, V>>,
    registered: AtomicBool,
}

impl<V: Default> Family<V> {
    const fn new(name: &'static str, help: &'static str, labels: &'static [&'static str]) -> Self {
        Self {
            name,
            help,
            labels,
            values: RwLock::new(BTreeMap::new()),
            registered: AtomicBool::new(false),
        }
    }

    fn with<R>(&self, labels: &[&str], work: impl Fn(&V) -> R) -> R {
        debug_assert_eq!(labels.len(), self.labels.len(), "{}", self.name);
        let key = join(labels.iter().copied());
        if let Some(value) = self
            .values
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
        {
            return work(value);
        }
        let mut values = self.values.write().unwrap_or_else(PoisonError::into_inner);
        let mut key = join(labels.iter().map(|label| safe(label)));
        if !values.contains_key(&key) && values.len() >= MAX_SERIES {
            OVERFLOWED.fetch_add(1, Relaxed);
            key = join(labels.iter().map(|_| "other"));
        }
        work(values.entry(key).or_default())
    }

    fn head(&self, out: &mut String, kind: &str) {
        head(out, self.name, self.help, kind);
    }

    fn each(&self, mut work: impl FnMut(&str, &V)) {
        for (key, value) in &*self.values.read().unwrap_or_else(PoisonError::into_inner) {
            let labels = if self.labels.is_empty() {
                String::new()
            } else {
                pairs(self.labels.iter().copied().zip(key.split(SEPARATOR)))
            };
            work(&labels, value);
        }
    }

    fn register(&self, metric: &'static dyn Render) {
        if !self.registered.swap(true, Relaxed) {
            REGISTERED
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(metric);
        }
    }
}

fn join<'a>(labels: impl Iterator<Item = &'a str>) -> String {
    let mut key = String::with_capacity(64);
    for (index, label) in labels.enumerate() {
        if index > 0 {
            key.push(SEPARATOR);
        }
        key.push_str(label);
    }
    key
}

/// A label that nobody should have passed does not get into the output.
fn safe(label: &str) -> &str {
    let is_plain =
        label.len() <= MAX_LABEL && !label.contains('@') && !label.chars().any(char::is_control);
    if is_plain {
        label
    } else {
        "invalid"
    }
}

/// `a="1",b="2"`
fn pairs<'a>(labels: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    let mut text = String::new();
    for (name, value) in labels {
        if !text.is_empty() {
            text.push(',');
        }
        let value = value.replace('\\', "\\\\").replace('"', "\\\"");
        let _ = write!(text, "{name}=\"{}\"", value.replace('\n', "\\n"));
    }
    text
}

fn head(out: &mut String, name: &str, help: &str, kind: &str) {
    let _ = write!(out, "# HELP {name} {help}\n# TYPE {name} {kind}\n");
}

fn line(out: &mut String, name: &str, labels: &str, value: f64) {
    let _ = if labels.is_empty() {
        writeln!(out, "{name} {value}")
    } else {
        writeln!(out, "{name}{{{labels}}} {value}")
    };
}

/// Only ever grows.
pub struct Counter(Family<AtomicU64>);

impl Counter {
    pub const fn new(
        name: &'static str,
        help: &'static str,
        labels: &'static [&'static str],
    ) -> Self {
        Self(Family::new(name, help, labels))
    }

    /// With 0 the series appears before anything happened, so that the first
    /// time is seen as a change.
    pub fn add(&'static self, labels: &[&str], amount: u64) {
        self.0.register(self);
        self.0
            .with(labels, |value| value.fetch_add(amount, Relaxed));
    }

    /// Current count for one known series, without rendering the registry.
    pub fn value(&self, labels: &[&str]) -> u64 {
        self.0.with(labels, |value| value.load(Relaxed))
    }

    /// Of all labels together.
    pub fn total(&self) -> u64 {
        let mut total = 0;
        self.0.each(|_, value| total += value.load(Relaxed));
        total
    }
}

impl Render for Counter {
    fn name(&self) -> &'static str {
        self.0.name
    }

    fn render(&self, out: &mut String) {
        self.0.head(out, "counter");
        self.0.each(|labels, value| {
            line(out, self.0.name, labels, value.load(Relaxed) as f64);
        });
    }
}

#[derive(Default)]
struct Bits(AtomicU64);

/// Goes up and down.
pub struct Gauge(Family<Bits>);

impl Gauge {
    pub const fn new(
        name: &'static str,
        help: &'static str,
        labels: &'static [&'static str],
    ) -> Self {
        Self(Family::new(name, help, labels))
    }

    pub fn set(&'static self, labels: &[&str], value: f64) {
        self.0.register(self);
        self.0
            .with(labels, |bits| bits.0.store(value.to_bits(), Relaxed));
    }

    pub fn add(&'static self, labels: &[&str], change: f64) {
        self.0.register(self);
        self.0.with(labels, |bits| {
            let _ = bits.0.fetch_update(Relaxed, Relaxed, |old| {
                Some((f64::from_bits(old) + change).to_bits())
            });
        });
    }

    pub fn value(&self, labels: &[&str]) -> f64 {
        self.0
            .with(labels, |bits| f64::from_bits(bits.0.load(Relaxed)))
    }

    /// For the time of the last success of something.
    pub fn set_to_now(&'static self, labels: &[&str]) {
        self.set(labels, unix_seconds());
    }
}

impl Render for Gauge {
    fn name(&self) -> &'static str {
        self.0.name
    }

    fn render(&self, out: &mut String) {
        self.0.head(out, "gauge");
        self.0.each(|labels, bits| {
            line(
                out,
                self.0.name,
                labels,
                f64::from_bits(bits.0.load(Relaxed)),
            );
        });
    }
}

#[derive(Default)]
struct Observed {
    /// How many fell between the bound before and this one; the last: above all.
    buckets: [AtomicU64; BOUNDS.len() + 1],
    nanoseconds: AtomicU64,
}

/// How long something took.
pub struct Histogram(Family<Observed>);

impl Histogram {
    pub const fn new(
        name: &'static str,
        help: &'static str,
        labels: &'static [&'static str],
    ) -> Self {
        Self(Family::new(name, help, labels))
    }

    pub fn observe(&'static self, labels: &[&str], time: std::time::Duration) {
        self.0.register(self);
        let seconds = time.as_secs_f64();
        let bucket = BOUNDS
            .iter()
            .position(|bound| seconds <= *bound)
            .unwrap_or(BOUNDS.len());
        let nanoseconds = u64::try_from(time.as_nanos()).unwrap_or(u64::MAX);
        self.0.with(labels, |observed| {
            observed.buckets[bucket].fetch_add(1, Relaxed);
            observed.nanoseconds.fetch_add(nanoseconds, Relaxed);
        });
    }
}

impl Render for Histogram {
    fn name(&self) -> &'static str {
        self.0.name
    }

    fn render(&self, out: &mut String) {
        self.0.head(out, "histogram");
        let name = self.0.name;
        self.0.each(|labels, observed| {
            let comma = if labels.is_empty() { "" } else { "," };
            let mut count = 0;
            for (index, bucket) in observed.buckets.iter().enumerate() {
                count += bucket.load(Relaxed);
                let _ = match BOUNDS.get(index) {
                    Some(bound) => {
                        writeln!(
                            out,
                            "{name}_bucket{{{labels}{comma}le=\"{bound}\"}} {count}"
                        )
                    }
                    None => writeln!(out, "{name}_bucket{{{labels}{comma}le=\"+Inf\"}} {count}"),
                };
            }
            let seconds = observed.nanoseconds.load(Relaxed) as f64 / 1e9;
            line(out, &format!("{name}_sum"), labels, seconds);
            line(out, &format!("{name}_count"), labels, count as f64);
        });
    }
}

/// A value that is read when somebody asks, instead of being kept.
#[derive(Debug, Clone, PartialEq)]
pub struct Figure {
    pub name: &'static str,
    pub help: &'static str,
    pub labels: Vec<(&'static str, String)>,
    pub value: f64,
}

/// Every metric of this process, and `read`, as Prometheus reads them.
pub fn render(read: &[Figure]) -> String {
    let mut out = String::with_capacity(16 * 1024);
    let mut metrics = REGISTERED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    metrics.sort_by_key(|metric| metric.name());
    for metric in metrics {
        metric.render(&mut out);
    }
    // All lines of a name have to follow each other.
    let mut read = read.iter().collect::<Vec<_>>();
    read.sort_by_key(|figure| figure.name);
    let mut last = "";
    for figure in read {
        if figure.name != last {
            last = figure.name;
            head(&mut out, figure.name, figure.help, "gauge");
        }
        let labels = pairs(
            figure
                .labels
                .iter()
                .map(|(name, value)| (*name, safe(value))),
        );
        line(&mut out, figure.name, &labels, figure.value);
    }
    let name = "universus_metric_series_refused_total";
    head(&mut out, name, "Values counted as 'other'", "counter");
    line(&mut out, name, "", OVERFLOWED.load(Relaxed) as f64);
    out
}

pub(crate) fn unix_seconds() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_output_is_what_prometheus_reads() {
        static COUNT: Counter = Counter::new("universus_test_count_total", "Things", &["kind"]);
        static LEVEL: Gauge = Gauge::new("universus_test_level", "Level", &[]);
        static TIME: Histogram = Histogram::new("universus_test_seconds", "Time", &["job"]);
        COUNT.add(&["b"], 0);
        COUNT.add(&["a\"\\"], 2);
        COUNT.add(&["a\"\\"], 1);
        LEVEL.set(&[], 4.0);
        LEVEL.add(&[], -1.5);
        TIME.observe(&["x"], Duration::from_millis(7));
        TIME.observe(&["x"], Duration::from_millis(300));
        TIME.observe(&["x"], Duration::from_secs(9));
        let read = |label: &str, value| Figure {
            name: "universus_test_read",
            help: "Read",
            labels: vec![("shard", label.to_string())],
            value,
        };
        let text = render(&[read("shard-1", 1.0), read("shard-2", 0.0)]);
        for expected in [
            "# HELP universus_test_count_total Things\n# TYPE universus_test_count_total counter\n\
             universus_test_count_total{kind=\"a\\\"\\\\\"} 3\n\
             universus_test_count_total{kind=\"b\"} 0\n",
            "# TYPE universus_test_level gauge\nuniversus_test_level 2.5\n",
            "universus_test_seconds_bucket{job=\"x\",le=\"0.005\"} 0\n\
             universus_test_seconds_bucket{job=\"x\",le=\"0.01\"} 1\n",
            "universus_test_seconds_bucket{job=\"x\",le=\"5\"} 2\n\
             universus_test_seconds_bucket{job=\"x\",le=\"+Inf\"} 3\n\
             universus_test_seconds_sum{job=\"x\"} 9.307\n\
             universus_test_seconds_count{job=\"x\"} 3\n",
            "# TYPE universus_test_read gauge\nuniversus_test_read{shard=\"shard-1\"} 1\n\
             universus_test_read{shard=\"shard-2\"} 0\n",
        ] {
            assert!(text.contains(expected), "{expected}\n---\n{text}");
        }
        assert_eq!(COUNT.total(), 3);
    }

    #[test]
    fn labels_are_bounded_and_hold_no_address() {
        static MANY: Counter = Counter::new("universus_test_many_total", "Many", &["a", "b"]);
        for number in 0..MAX_SERIES + 50 {
            MANY.add(&[&number.to_string(), "x"], 1);
        }
        MANY.0.each(|labels, value| {
            if labels == "a=\"other\",b=\"other\"" {
                assert_eq!(value.load(Relaxed), 50);
            }
        });
        assert_eq!(MANY.0.values.read().unwrap().len(), MAX_SERIES + 1);
        assert_eq!(MANY.total(), MAX_SERIES as u64 + 50);
        assert_eq!(safe("anna@example.com"), "invalid");
        assert_eq!(safe("a\u{1f}b"), "invalid");
        assert_eq!(safe(&"x".repeat(101)), "invalid");
        assert_eq!(safe("/api/planets/:id"), "/api/planets/:id");
    }

    #[test]
    fn counting_is_right_with_many_threads() {
        static BUSY: Counter = Counter::new("universus_test_busy_total", "Busy", &["thread"]);
        std::thread::scope(|scope| {
            for thread in 0..8 {
                scope.spawn(move || {
                    for _ in 0..10_000 {
                        BUSY.add(&[if thread % 2 == 0 { "even" } else { "odd" }], 1);
                    }
                });
            }
        });
        assert_eq!(BUSY.total(), 80_000);
    }
}
