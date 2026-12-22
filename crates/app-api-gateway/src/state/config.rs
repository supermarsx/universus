//! Game configuration parameters, delegated to `platform_config::ConfigStore`.

use super::AppState;

#[derive(Clone)]
pub struct ConfigParameterSnapshot {
    pub key: String,
    pub category: String,
    pub value: String,
    pub default_value: String,
    pub data_type: String,
    pub description: String,
}

#[derive(Clone)]
pub struct ConfigHistorySnapshot {
    pub change_id: i64,
    pub parameter_key: String,
    pub old_value: String,
    pub new_value: String,
    pub reason: String,
}

impl AppState {
    pub fn config_parameters(&self, category: Option<&str>) -> Vec<ConfigParameterSnapshot> {
        let config_store = self.config_inner.lock().expect("app state poisoned");
        let mut parameters = config_store
            .list(category)
            .into_iter()
            .map(config_param_to_snapshot)
            .collect::<Vec<_>>();
        parameters.sort_by(|left, right| left.key.cmp(&right.key));
        parameters
    }

    pub fn config_parameter(&self, key: &str) -> Option<ConfigParameterSnapshot> {
        let config_store = self.config_inner.lock().expect("app state poisoned");
        config_store.get(key).map(config_param_to_snapshot)
    }

    pub fn update_config_parameter(
        &self,
        key: &str,
        value: String,
        reason: String,
    ) -> Result<ConfigParameterSnapshot, &'static str> {
        let mut config_store = self.config_inner.lock().expect("app state poisoned");
        match config_store.set(key, &value, &reason) {
            Ok(param) => Ok(config_param_to_snapshot(&param)),
            Err(_) => Err("Parameter not found"),
        }
    }

    pub fn config_history(&self, limit: usize) -> Vec<ConfigHistorySnapshot> {
        let config_store = self.config_inner.lock().expect("app state poisoned");
        config_store
            .history
            .list_changes(limit.max(1))
            .into_iter()
            .map(|change| ConfigHistorySnapshot {
                change_id: change.change_id as i64,
                parameter_key: change.parameter_key.clone(),
                old_value: change.old_value.clone(),
                new_value: change.new_value.clone(),
                reason: change.reason.clone(),
            })
            .collect()
    }
}

/// Convert a `platform_config::ConfigParameter` to our snapshot type.
fn config_param_to_snapshot(param: &platform_config::ConfigParameter) -> ConfigParameterSnapshot {
    ConfigParameterSnapshot {
        key: param.key.clone(),
        category: param.category.clone(),
        value: param.value.clone(),
        default_value: param.default_value.clone(),
        data_type: format!("{:?}", param.data_type).to_lowercase(),
        description: param.description.clone(),
    }
}
