//! Analytics counters used when no database is available.

use std::collections::HashMap;

use super::AppState;

#[derive(Default)]
pub(super) struct AnalyticsState {
    total_events: i64,
    by_type: HashMap<String, i64>,
}

#[derive(Clone)]
pub struct AnalyticsUsageSnapshot {
    pub total_events: i64,
    pub active_users: i64,
    pub by_type: Vec<(String, i64)>,
}

impl AppState {
    pub fn track_analytics_event(&self, event_type: &str) {
        let mut analytics_state = self.analytics_inner.lock().expect("app state poisoned");
        analytics_state.total_events += 1;
        *analytics_state
            .by_type
            .entry(event_type.to_string())
            .or_insert(0) += 1;
    }

    pub fn analytics_usage(&self, _days: i32) -> AnalyticsUsageSnapshot {
        let analytics_state = self.analytics_inner.lock().expect("app state poisoned");
        let mut by_type = analytics_state
            .by_type
            .iter()
            .map(|(key, value)| (key.clone(), *value))
            .collect::<Vec<_>>();
        by_type.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));

        AnalyticsUsageSnapshot {
            total_events: analytics_state.total_events,
            active_users: (analytics_state.total_events / 3).max(1),
            by_type,
        }
    }
}
