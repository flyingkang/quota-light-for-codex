use std::collections::HashMap;

use serde::Deserialize;

use crate::domain::{
    classify_remaining, unlimited_five_hour_window, QuotaWindow, Settings, WindowKind,
    FIVE_HOUR_MINS, WEEKLY_MINS,
};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountResult {
    #[serde(default)]
    pub account: Option<Account>,
    pub requires_openai_auth: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RateLimitsResult {
    pub rate_limits: RateLimitSnapshot,
    #[serde(default)]
    pub rate_limits_by_limit_id: Option<HashMap<String, RateLimitSnapshot>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RateLimitSnapshot {
    #[serde(default)]
    pub primary: Option<RateLimitWindow>,
    #[serde(default)]
    pub secondary: Option<RateLimitWindow>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RateLimitWindow {
    pub used_percent: i32,
    #[serde(default)]
    pub window_duration_mins: Option<i64>,
    #[serde(default)]
    pub resets_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedLimits {
    pub five_hour: Option<QuotaWindow>,
    pub weekly: Option<QuotaWindow>,
}

pub fn extract_limits(
    result: &RateLimitsResult,
    settings: &Settings,
) -> Result<ExtractedLimits, String> {
    let mut snapshots = Vec::new();
    if let Some(by_id) = result.rate_limits_by_limit_id.as_ref() {
        if let Some(codex) = by_id.get("codex") {
            snapshots.push(codex);
        }
    }
    snapshots.push(&result.rate_limits);

    let mut five_hour = None;
    let mut weekly = None;
    for snapshot in snapshots {
        for window in [snapshot.primary.as_ref(), snapshot.secondary.as_ref()]
            .into_iter()
            .flatten()
        {
            match window.window_duration_mins {
                Some(FIVE_HOUR_MINS) if five_hour.is_none() => {
                    five_hour = Some(convert_window(WindowKind::FiveHour, window, settings)?);
                }
                Some(WEEKLY_MINS) if weekly.is_none() => {
                    weekly = Some(convert_window(WindowKind::Weekly, window, settings)?);
                }
                _ => {}
            }
        }
    }
    if five_hour.is_none() && weekly.is_some() {
        five_hour = Some(unlimited_five_hour_window());
    }

    Ok(ExtractedLimits { five_hour, weekly })
}

fn convert_window(
    kind: WindowKind,
    window: &RateLimitWindow,
    settings: &Settings,
) -> Result<QuotaWindow, String> {
    if !(0..=100).contains(&window.used_percent) {
        return Err(format!(
            "{}额度返回了无效百分比：{}",
            kind.label(),
            window.used_percent
        ));
    }
    let duration = window
        .window_duration_mins
        .ok_or_else(|| format!("{}额度缺少窗口时长", kind.label()))?;
    let remaining = 100 - window.used_percent;
    Ok(QuotaWindow {
        kind,
        label: kind.label().into(),
        used_percent: window.used_percent,
        remaining_percent: remaining,
        window_duration_mins: duration,
        resets_at: window.resets_at,
        light: classify_remaining(remaining, settings),
        is_unlimited: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::LightLevel;

    const FULL_RESPONSE: &str = r#"
    {
      "rateLimits": {
        "limitId": "codex",
        "primary": {"usedPercent": 24, "windowDurationMins": 300, "resetsAt": 1900000000},
        "secondary": {"usedPercent": 61, "windowDurationMins": 10080, "resetsAt": 1900600000},
        "futureField": {"safeToIgnore": true}
      },
      "rateLimitsByLimitId": null,
      "rateLimitResetCredits": null
    }
    "#;

    #[test]
    fn extracts_five_hour_and_weekly_windows() {
        let parsed: RateLimitsResult = serde_json::from_str(FULL_RESPONSE).unwrap();
        let limits = extract_limits(&parsed, &Settings::default()).unwrap();
        let five = limits.five_hour.unwrap();
        let week = limits.weekly.unwrap();
        assert_eq!(five.remaining_percent, 76);
        assert_eq!(five.kind, WindowKind::FiveHour);
        assert_eq!(week.remaining_percent, 39);
        assert_eq!(week.kind, WindowKind::Weekly);
    }

    #[test]
    fn prefers_codex_bucket_but_does_not_assume_primary_order() {
        let fixture = r#"
        {
          "rateLimits": {"primary": {"usedPercent": 99, "windowDurationMins": 777}},
          "rateLimitsByLimitId": {
            "other": {"primary": {"usedPercent": 5, "windowDurationMins": 300}},
            "codex": {
              "primary": {"usedPercent": 40, "windowDurationMins": 10080},
              "secondary": {"usedPercent": 15, "windowDurationMins": 300}
            }
          }
        }
        "#;
        let parsed: RateLimitsResult = serde_json::from_str(fixture).unwrap();
        let limits = extract_limits(&parsed, &Settings::default()).unwrap();
        assert_eq!(limits.five_hour.unwrap().remaining_percent, 85);
        assert_eq!(limits.weekly.unwrap().remaining_percent, 60);
    }

    #[test]
    fn missing_or_null_windows_are_not_invented() {
        let fixture = r#"{"rateLimits":{"primary":null,"secondary":{"usedPercent":10}}}"#;
        let parsed: RateLimitsResult = serde_json::from_str(fixture).unwrap();
        let limits = extract_limits(&parsed, &Settings::default()).unwrap();
        assert!(limits.five_hour.is_none());
        assert!(limits.weekly.is_none());
    }

    #[test]
    fn treats_missing_five_hour_as_unlimited_when_weekly_is_present() {
        let fixture = r#"
        {
          "rateLimits": {
            "primary": {"usedPercent": 0, "windowDurationMins": 10080, "resetsAt": 1900600000}
          }
        }
        "#;
        let parsed: RateLimitsResult = serde_json::from_str(fixture).unwrap();
        let limits = extract_limits(&parsed, &Settings::default()).unwrap();
        let five = limits.five_hour.unwrap();
        let weekly = limits.weekly.unwrap();
        assert!(five.is_unlimited);
        assert_eq!(five.remaining_percent, 100);
        assert_eq!(five.light, LightLevel::Green);
        assert_eq!(weekly.remaining_percent, 100);
    }

    #[test]
    fn does_not_mix_windows_from_different_limit_buckets() {
        let fixture = r#"
        {
          "rateLimits": {"primary": {"usedPercent": 20, "windowDurationMins": 300}},
          "rateLimitsByLimitId": {
            "codex": {"primary": {"usedPercent": 20, "windowDurationMins": 300}},
            "codex_other": {"primary": {"usedPercent": 90, "windowDurationMins": 10080}}
          }
        }
        "#;
        let parsed: RateLimitsResult = serde_json::from_str(fixture).unwrap();
        let limits = extract_limits(&parsed, &Settings::default()).unwrap();
        assert_eq!(limits.five_hour.unwrap().remaining_percent, 80);
        assert!(limits.weekly.is_none());
    }

    #[test]
    fn invalid_percentage_is_a_hard_error() {
        let fixture = r#"
          {"rateLimits":{"primary":{"usedPercent":101,"windowDurationMins":300}}}
        "#;
        let parsed: RateLimitsResult = serde_json::from_str(fixture).unwrap();
        let error = extract_limits(&parsed, &Settings::default()).unwrap_err();
        assert!(error.contains("无效百分比"));
    }

    #[test]
    fn account_parser_tolerates_future_fields() {
        let fixture = r#"
          {"account":{"type":"chatgpt","email":null,"planType":"future","new":1},
           "requiresOpenaiAuth":true,"another":"field"}
        "#;
        let parsed: AccountResult = serde_json::from_str(fixture).unwrap();
        assert_eq!(parsed.account.unwrap().kind, "chatgpt");
        assert!(parsed.requires_openai_auth);
    }
}
