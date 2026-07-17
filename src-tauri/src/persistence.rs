use tauri::{AppHandle, Runtime};
use tauri_plugin_store::StoreExt;

use crate::domain::{AlertMemory, Settings};

const STORE_FILE: &str = "settings.json";
const SETTINGS_KEY: &str = "settings";
const ALERT_MEMORY_KEY: &str = "alertMemory";

pub fn load_settings<R: Runtime>(app: &AppHandle<R>) -> Settings {
    let Ok(store) = app.store(STORE_FILE) else {
        return Settings::default();
    };
    decode_settings(store.get(SETTINGS_KEY))
}

pub fn save_settings<R: Runtime>(app: &AppHandle<R>, settings: &Settings) -> Result<(), String> {
    let store = app.store(STORE_FILE).map_err(|error| error.to_string())?;
    let value = serde_json::to_value(settings).map_err(|error| error.to_string())?;
    store.set(SETTINGS_KEY, value);
    store.save().map_err(|error| error.to_string())
}

pub fn load_alert_memory<R: Runtime>(app: &AppHandle<R>) -> AlertMemory {
    let Ok(store) = app.store(STORE_FILE) else {
        return AlertMemory::default();
    };
    decode_alert_memory(store.get(ALERT_MEMORY_KEY))
}

pub fn save_alert_memory<R: Runtime>(
    app: &AppHandle<R>,
    memory: &AlertMemory,
) -> Result<(), String> {
    let store = app.store(STORE_FILE).map_err(|error| error.to_string())?;
    let value = serde_json::to_value(memory).map_err(|error| error.to_string())?;
    store.set(ALERT_MEMORY_KEY, value);
    store.save().map_err(|error| error.to_string())
}

fn decode_settings(value: Option<serde_json::Value>) -> Settings {
    value
        .and_then(|value| serde_json::from_value::<Settings>(value).ok())
        .and_then(|settings| settings.normalized().ok())
        .unwrap_or_default()
}

fn decode_alert_memory(value: Option<serde_json::Value>) -> AlertMemory {
    value
        .and_then(|value| serde_json::from_value::<AlertMemory>(value).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{AlertSlot, LightLevel};

    #[test]
    fn settings_round_trip_preserves_user_choices() {
        let settings = Settings {
            poll_interval_seconds: 300,
            yellow_threshold: 25,
            red_threshold: 8,
            notifications_enabled: false,
            launch_at_login: true,
            codex_path: Some("/custom/codex".into()),
        };
        let encoded = serde_json::to_value(&settings).unwrap();
        assert_eq!(decode_settings(Some(encoded)), settings);
    }

    #[test]
    fn corrupt_or_invalid_settings_fall_back_to_safe_defaults() {
        assert_eq!(
            decode_settings(Some(serde_json::json!({ "pollIntervalSeconds": 1 }))),
            Settings::default()
        );
        assert_eq!(
            decode_settings(Some(serde_json::json!("not settings"))),
            Settings::default()
        );
    }

    #[test]
    fn alert_memory_round_trip_prevents_restart_duplicates() {
        let memory = AlertMemory {
            five_hour: AlertSlot {
                reset_at: Some(123),
                last_notified: Some(LightLevel::Red),
                last_remaining_percent: Some(4),
            },
            weekly: AlertSlot::default(),
        };
        let encoded = serde_json::to_value(&memory).unwrap();
        assert_eq!(decode_alert_memory(Some(encoded)), memory);
    }
}
