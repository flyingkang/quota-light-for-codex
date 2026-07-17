use serde::{Deserialize, Serialize};

pub const FIVE_HOUR_MINS: i64 = 5 * 60;
pub const WEEKLY_MINS: i64 = 7 * 24 * 60;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum LightLevel {
    Gray,
    Green,
    Yellow,
    Red,
}

impl LightLevel {
    pub fn alert_severity(self) -> u8 {
        match self {
            Self::Gray | Self::Green => 0,
            Self::Yellow => 1,
            Self::Red => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum WindowKind {
    FiveHour,
    Weekly,
}

impl WindowKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::FiveHour => "5 小时",
            Self::Weekly => "一周",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct QuotaWindow {
    pub kind: WindowKind,
    pub label: String,
    pub used_percent: i32,
    pub remaining_percent: i32,
    pub window_duration_mins: i64,
    pub resets_at: Option<i64>,
    pub light: LightLevel,
    #[serde(default)]
    pub is_unlimited: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ConnectionStatus {
    Starting,
    Connecting,
    Online,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DashboardState {
    pub connection: ConnectionStatus,
    pub light: LightLevel,
    pub five_hour: Option<QuotaWindow>,
    pub weekly: Option<QuotaWindow>,
    pub updated_at: Option<i64>,
    pub error: Option<String>,
    pub codex_path: Option<String>,
}

impl Default for DashboardState {
    fn default() -> Self {
        Self {
            connection: ConnectionStatus::Starting,
            light: LightLevel::Gray,
            five_hour: None,
            weekly: None,
            updated_at: None,
            error: None,
            codex_path: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub poll_interval_seconds: u64,
    pub yellow_threshold: i32,
    pub red_threshold: i32,
    pub notifications_enabled: bool,
    pub launch_at_login: bool,
    pub codex_path: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            poll_interval_seconds: 120,
            yellow_threshold: 30,
            red_threshold: 10,
            notifications_enabled: true,
            launch_at_login: false,
            codex_path: None,
        }
    }
}

impl Settings {
    pub fn normalized(mut self) -> Result<Self, String> {
        if !(60..=900).contains(&self.poll_interval_seconds) {
            return Err("刷新间隔必须在 60 到 900 秒之间".into());
        }
        if !(1..=50).contains(&self.red_threshold) {
            return Err("红灯阈值必须在 1% 到 50% 之间".into());
        }
        if !(2..=90).contains(&self.yellow_threshold) {
            return Err("黄灯阈值必须在 2% 到 90% 之间".into());
        }
        if self.red_threshold >= self.yellow_threshold {
            return Err("红灯阈值必须小于黄灯阈值".into());
        }
        self.codex_path = self
            .codex_path
            .take()
            .map(|path| path.trim().to_string())
            .filter(|path| !path.is_empty());
        Ok(self)
    }
}

pub fn classify_remaining(remaining_percent: i32, settings: &Settings) -> LightLevel {
    if remaining_percent <= settings.red_threshold {
        LightLevel::Red
    } else if remaining_percent <= settings.yellow_threshold {
        LightLevel::Yellow
    } else {
        LightLevel::Green
    }
}

pub fn overall_light(five_hour: Option<&QuotaWindow>, weekly: Option<&QuotaWindow>) -> LightLevel {
    let (Some(five_hour), Some(weekly)) = (five_hour, weekly) else {
        return LightLevel::Gray;
    };

    if five_hour.light == LightLevel::Red || weekly.light == LightLevel::Red {
        LightLevel::Red
    } else if five_hour.light == LightLevel::Yellow || weekly.light == LightLevel::Yellow {
        LightLevel::Yellow
    } else if five_hour.light == LightLevel::Green && weekly.light == LightLevel::Green {
        LightLevel::Green
    } else {
        LightLevel::Gray
    }
}

pub fn unlimited_five_hour_window() -> QuotaWindow {
    QuotaWindow {
        kind: WindowKind::FiveHour,
        label: WindowKind::FiveHour.label().into(),
        used_percent: 0,
        remaining_percent: 100,
        window_duration_mins: FIVE_HOUR_MINS,
        resets_at: None,
        light: LightLevel::Green,
        is_unlimited: true,
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct AlertMemory {
    pub five_hour: AlertSlot,
    pub weekly: AlertSlot,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct AlertSlot {
    pub reset_at: Option<i64>,
    pub last_notified: Option<LightLevel>,
    pub last_remaining_percent: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertEvent {
    pub kind: WindowKind,
    pub level: LightLevel,
    pub remaining_percent: i32,
    pub resets_at: Option<i64>,
}

impl AlertMemory {
    pub fn pending_events(&mut self, state: &DashboardState) -> Vec<AlertEvent> {
        let mut events = Vec::new();
        if let Some(window) = state.five_hour.as_ref() {
            Self::collect_for_slot(&mut self.five_hour, window, &mut events);
        }
        if let Some(window) = state.weekly.as_ref() {
            Self::collect_for_slot(&mut self.weekly, window, &mut events);
        }
        events
    }

    pub fn mark_delivered(&mut self, events: &[AlertEvent]) {
        for event in events {
            let slot = match event.kind {
                WindowKind::FiveHour => &mut self.five_hour,
                WindowKind::Weekly => &mut self.weekly,
            };
            if event.level.alert_severity()
                > slot
                    .last_notified
                    .map(LightLevel::alert_severity)
                    .unwrap_or(0)
            {
                slot.last_notified = Some(event.level);
            }
        }
    }

    fn collect_for_slot(slot: &mut AlertSlot, window: &QuotaWindow, events: &mut Vec<AlertEvent>) {
        let remaining_increased = slot
            .last_remaining_percent
            .is_some_and(|previous| window.remaining_percent >= previous.saturating_add(5));
        if slot.reset_at != window.resets_at || remaining_increased {
            slot.reset_at = window.resets_at;
            slot.last_notified = None;
        }
        slot.last_remaining_percent = Some(window.remaining_percent);

        if window.light == LightLevel::Green {
            slot.last_notified = None;
            return;
        }

        let current = window.light.alert_severity();
        let delivered = slot
            .last_notified
            .map(LightLevel::alert_severity)
            .unwrap_or(0);
        if current > delivered {
            events.push(AlertEvent {
                kind: window.kind,
                level: window.light,
                remaining_percent: window.remaining_percent,
                resets_at: window.resets_at,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(kind: WindowKind, remaining: i32, reset: i64, settings: &Settings) -> QuotaWindow {
        QuotaWindow {
            kind,
            label: kind.label().into(),
            used_percent: 100 - remaining,
            remaining_percent: remaining,
            window_duration_mins: match kind {
                WindowKind::FiveHour => FIVE_HOUR_MINS,
                WindowKind::Weekly => WEEKLY_MINS,
            },
            resets_at: Some(reset),
            light: classify_remaining(remaining, settings),
            is_unlimited: false,
        }
    }

    fn dashboard(five: QuotaWindow, weekly: QuotaWindow) -> DashboardState {
        DashboardState {
            connection: ConnectionStatus::Online,
            light: overall_light(Some(&five), Some(&weekly)),
            five_hour: Some(five),
            weekly: Some(weekly),
            updated_at: Some(1),
            error: None,
            codex_path: Some("/fake/codex".into()),
        }
    }

    #[test]
    fn thresholds_are_inclusive_at_warning_boundaries() {
        let settings = Settings::default();
        assert_eq!(classify_remaining(31, &settings), LightLevel::Green);
        assert_eq!(classify_remaining(30, &settings), LightLevel::Yellow);
        assert_eq!(classify_remaining(11, &settings), LightLevel::Yellow);
        assert_eq!(classify_remaining(10, &settings), LightLevel::Red);
        assert_eq!(classify_remaining(0, &settings), LightLevel::Red);
    }

    #[test]
    fn missing_window_is_gray_instead_of_false_green() {
        let settings = Settings::default();
        let five = window(WindowKind::FiveHour, 80, 10, &settings);
        assert_eq!(overall_light(Some(&five), None), LightLevel::Gray);
    }

    #[test]
    fn alerts_only_fire_when_severity_worsens() {
        let settings = Settings::default();
        let mut memory = AlertMemory::default();
        let yellow = dashboard(
            window(WindowKind::FiveHour, 25, 100, &settings),
            window(WindowKind::Weekly, 90, 200, &settings),
        );

        let first = memory.pending_events(&yellow);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].level, LightLevel::Yellow);
        memory.mark_delivered(&first);
        assert!(memory.pending_events(&yellow).is_empty());

        let red = dashboard(
            window(WindowKind::FiveHour, 8, 100, &settings),
            window(WindowKind::Weekly, 90, 200, &settings),
        );
        let second = memory.pending_events(&red);
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].level, LightLevel::Red);
    }

    #[test]
    fn reset_rearms_an_alert() {
        let settings = Settings::default();
        let mut memory = AlertMemory::default();
        let first_state = dashboard(
            window(WindowKind::FiveHour, 9, 100, &settings),
            window(WindowKind::Weekly, 90, 200, &settings),
        );
        let first = memory.pending_events(&first_state);
        memory.mark_delivered(&first);
        assert!(memory.pending_events(&first_state).is_empty());

        let next_window = dashboard(
            window(WindowKind::FiveHour, 9, 300, &settings),
            window(WindowKind::Weekly, 90, 200, &settings),
        );
        assert_eq!(memory.pending_events(&next_window).len(), 1);
    }

    #[test]
    fn increased_remaining_rearms_when_reset_time_is_missing() {
        let settings = Settings::default();
        let mut memory = AlertMemory::default();
        let mut first = window(WindowKind::FiveHour, 8, 100, &settings);
        first.resets_at = None;
        let weekly = window(WindowKind::Weekly, 90, 200, &settings);
        let first_state = dashboard(first, weekly.clone());
        let alerts = memory.pending_events(&first_state);
        memory.mark_delivered(&alerts);
        assert!(memory.pending_events(&first_state).is_empty());

        let mut next = window(WindowKind::FiveHour, 20, 100, &settings);
        next.resets_at = None;
        let next_state = dashboard(next, weekly);
        assert_eq!(memory.pending_events(&next_state).len(), 1);
    }

    #[test]
    fn invalid_settings_are_rejected() {
        let invalid = Settings {
            red_threshold: 30,
            yellow_threshold: 20,
            ..Settings::default()
        };
        assert!(invalid.normalized().is_err());

        let invalid_poll = Settings {
            poll_interval_seconds: 30,
            ..Settings::default()
        };
        assert!(invalid_poll.normalized().is_err());
    }
}
