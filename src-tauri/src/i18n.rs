use crate::domain::WindowKind;
#[cfg(target_os = "macos")]
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locale {
    ZhCn,
    En,
}

impl Locale {
    pub fn from_env() -> Self {
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG", "AppleLanguages"]
            .iter()
            .filter_map(|key| std::env::var(key).ok())
            .find(|value| !value.trim().is_empty())
            .unwrap_or_default()
            .to_lowercase();
        if is_chinese_locale(&locale)
            || macos_global_languages()
                .as_deref()
                .is_some_and(is_chinese_locale)
        {
            Self::ZhCn
        } else {
            Self::En
        }
    }

    pub fn show_details(self) -> &'static str {
        match self {
            Self::ZhCn => "显示详情",
            Self::En => "Show Details",
        }
    }

    pub fn show_main_window(self) -> &'static str {
        match self {
            Self::ZhCn => "显示主窗口",
            Self::En => "Show Main Window",
        }
    }

    pub fn refresh_now(self) -> &'static str {
        match self {
            Self::ZhCn => "立即刷新",
            Self::En => "Refresh Now",
        }
    }

    pub fn quit(self) -> &'static str {
        match self {
            Self::ZhCn => "退出",
            Self::En => "Quit",
        }
    }

    pub fn connecting(self) -> &'static str {
        match self {
            Self::ZhCn => "正在连接 Codex…",
            Self::En => "Connecting to Codex…",
        }
    }

    pub fn quota_normal(self) -> &'static str {
        match self {
            Self::ZhCn => "Codex 余量正常，点击查看详情",
            Self::En => "Codex quota is healthy. Click for details",
        }
    }

    pub fn quota_unavailable(self) -> &'static str {
        match self {
            Self::ZhCn => "Codex 余量尚未获取",
            Self::En => "Codex quota is not available yet",
        }
    }

    pub fn weekly_short(self) -> &'static str {
        match self {
            Self::ZhCn => "周",
            Self::En => "W",
        }
    }

    pub fn unlimited_short(self) -> &'static str {
        match self {
            Self::ZhCn => "暂不限",
            Self::En => "Unlimited",
        }
    }

    pub fn test_notification_title(self) -> &'static str {
        match self {
            Self::ZhCn => "Codex 额度灯提醒已开启",
            Self::En => "Quota Light for Codex alerts are enabled",
        }
    }

    pub fn test_notification_body(self) -> &'static str {
        match self {
            Self::ZhCn => "当 5 小时或一周余量进入黄灯、红灯时，你会收到提醒。",
            Self::En => {
                "You will be notified when the 5-hour or weekly quota enters yellow or red."
            }
        }
    }

    pub fn alert_title(self, is_red: bool) -> &'static str {
        match (self, is_red) {
            (Self::ZhCn, true) => "Codex 余量即将耗尽",
            (Self::ZhCn, false) => "Codex 余量偏低",
            (Self::En, true) => "Codex quota is nearly exhausted",
            (Self::En, false) => "Codex quota is low",
        }
    }

    pub fn window_label(self, kind: WindowKind) -> &'static str {
        match (self, kind) {
            (Self::ZhCn, WindowKind::FiveHour) => "5 小时",
            (Self::ZhCn, WindowKind::Weekly) => "一周",
            (Self::En, WindowKind::FiveHour) => "5 hours",
            (Self::En, WindowKind::Weekly) => "Weekly",
        }
    }

    pub fn alert_body_item(self, kind: WindowKind, remaining_percent: i32) -> String {
        match self {
            Self::ZhCn => format!("{}剩余 {remaining_percent}%", self.window_label(kind)),
            Self::En => format!("{} remaining {remaining_percent}%", self.window_label(kind)),
        }
    }

    pub fn list_separator(self) -> &'static str {
        match self {
            Self::ZhCn => "，",
            Self::En => ", ",
        }
    }
}

fn is_chinese_locale(locale: &str) -> bool {
    let normalized = locale.trim().to_lowercase();
    normalized.starts_with("zh") || normalized.contains("zh-hans") || normalized.contains("zh_cn")
}

fn macos_global_languages() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let output = Command::new("defaults")
            .args(["read", "-g", "AppleLanguages"])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        String::from_utf8(output.stdout).ok()
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_alert_body_item_is_localized() {
        assert_eq!(
            Locale::En.alert_body_item(WindowKind::FiveHour, 25),
            "5 hours remaining 25%"
        );
    }

    #[test]
    fn chinese_alert_body_item_is_localized() {
        assert_eq!(
            Locale::ZhCn.alert_body_item(WindowKind::Weekly, 7),
            "一周剩余 7%"
        );
    }

    #[test]
    fn detects_chinese_from_macos_language_list() {
        assert!(is_chinese_locale(r#"("zh-Hans-CN")"#));
    }

    #[test]
    fn main_window_menu_label_is_localized() {
        assert_eq!(Locale::ZhCn.show_main_window(), "显示主窗口");
        assert_eq!(Locale::En.show_main_window(), "Show Main Window");
    }
}
