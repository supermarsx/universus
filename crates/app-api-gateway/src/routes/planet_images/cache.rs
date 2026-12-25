//! Per-gateway LRU for finished pictures. Shared byte buffers let the HTTP
//! response outlive eviction without copying a full image under the lock.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use axum::body::Bytes;

const MIB: usize = 1024 * 1024;
const MAX_ENTRIES: usize = 8192;

#[derive(Clone, Hash, Eq, PartialEq)]
pub(super) struct Variant {
    pub name: Arc<str>,
    pub webp: bool,
}

#[derive(Clone)]
pub(super) struct Cache(Arc<Mutex<Entries>>);

#[derive(Default)]
struct Entries {
    budget: usize,
    used: usize,
    clock: u64,
    pictures: HashMap<Variant, (u64, Bytes)>,
    by_age: BTreeMap<u64, Variant>,
}

impl Cache {
    pub(super) fn configured() -> Self {
        let value = std::env::var("PLANET_IMAGE_CACHE_MIB").ok();
        Self::new(budget(value.as_deref()))
    }

    pub(super) fn new(budget: usize) -> Self {
        Self(Arc::new(Mutex::new(Entries {
            budget,
            ..Entries::default()
        })))
    }

    pub(super) fn get(&self, key: &Variant) -> Option<Bytes> {
        let mut entries = self.0.lock().ok()?;
        let (previous, bytes) = entries.pictures.get(key)?.clone();
        entries.by_age.remove(&previous);
        entries.touch(key, bytes.clone());
        Some(bytes)
    }

    pub(super) fn insert(&self, key: &Variant, data: Bytes) {
        let Ok(mut entries) = self.0.lock() else {
            return;
        };
        if data.is_empty() || data.len() > entries.budget || entries.pictures.contains_key(key) {
            return;
        }
        while entries.used + data.len() > entries.budget || entries.pictures.len() >= MAX_ENTRIES {
            let Some((_, oldest)) = entries.by_age.pop_first() else {
                return;
            };
            if let Some((_, bytes)) = entries.pictures.remove(&oldest) {
                entries.used -= bytes.len();
            }
        }
        entries.used += data.len();
        entries.touch(key, data);
    }
}

impl Entries {
    fn touch(&mut self, key: &Variant, data: Bytes) {
        self.clock += 1;
        self.by_age.insert(self.clock, key.clone());
        self.pictures.insert(key.clone(), (self.clock, data));
    }
}

fn budget(value: Option<&str>) -> usize {
    match value.map(str::trim).filter(|v| !v.is_empty()) {
        None => 64 * MIB,
        Some(raw) => match raw.parse::<usize>() {
            Ok(mib @ 0..=1024) => mib * MIB,
            _ => {
                tracing::warn!("PLANET_IMAGE_CACHE_MIB must be 0..=1024, disabling picture cache");
                0
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(name: &str) -> Variant {
        Variant {
            name: name.into(),
            webp: true,
        }
    }

    #[test]
    fn cache_limits_are_bounded_and_can_be_disabled() {
        assert_eq!(budget(None), 64 * MIB);
        assert_eq!(budget(Some(" 1024 ")), 1024 * MIB);
        for invalid in ["0", "1025", "-1", "unknown"] {
            let cache = Cache::new(budget(Some(invalid)));
            cache.insert(&image("a"), Bytes::from_static(b"x"));
            assert!(cache.get(&image("a")).is_none());
        }
    }

    #[test]
    fn evicts_by_recency_and_charges_concurrent_duplicate_fills_once() {
        let cache = Cache::new(5);
        let (a, b, c) = (image("a"), image("b"), image("c"));
        cache.insert(&a, Bytes::from_static(b"aa"));
        cache.insert(&b, Bytes::from_static(b"bbb"));
        cache.insert(&a, Bytes::from_static(b"aa"));
        cache.insert(&c, Bytes::from_static(b"too big"));
        assert!(cache.get(&c).is_none());
        let held = cache.get(&b).unwrap();
        assert!(cache.get(&a).is_some());
        cache.insert(&c, Bytes::from_static(b"ccc"));
        assert!(cache.get(&b).is_none());
        assert_eq!(held, "bbb");
        assert!(cache.get(&a).is_some());
        assert!(cache.get(&c).is_some());
        cache.insert(&b, Bytes::from_static(b"12345"));
        assert!(cache.get(&a).is_none());
        assert!(cache.get(&c).is_none());
    }
}
