use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT_NOTIFICATION_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionState {
    Prompt,
    Denied,
    Provisional,
    AlertsDisabled,
    SoundDisabled,
    Limited,
    Granted,
}

impl PermissionState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Denied => "denied",
            Self::Provisional => "provisional",
            Self::AlertsDisabled => "alerts-disabled",
            Self::SoundDisabled => "sound-disabled",
            Self::Limited => "limited",
            Self::Granted => "granted",
        }
    }

    fn needs_request(self) -> bool {
        matches!(self, Self::Prompt | Self::Provisional)
    }

    fn is_granted(self) -> bool {
        self == Self::Granted
    }

    fn unavailable_message(self) -> &'static str {
        match self {
            Self::Prompt => "尚未获得系统通知权限，请允许 Quota Light for Codex 发送通知",
            Self::Denied => {
                "系统通知已关闭，请在“系统设置 → 通知 → Quota Light for Codex”中开启“允许通知”"
            }
            Self::Provisional => {
                "macOS 当前仅允许静默通知，请在“系统设置 → 通知 → Quota Light for Codex”中开启完整提醒"
            }
            Self::AlertsDisabled => {
                "macOS 通知横幅已关闭，请在“系统设置 → 通知 → Quota Light for Codex”中将提醒样式设为“横幅”或“提醒”"
            }
            Self::SoundDisabled => {
                "macOS 通知声音已关闭，请在“系统设置 → 通知 → Quota Light for Codex”中开启“播放通知声音”"
            }
            Self::Limited => {
                "macOS 当前仅授予临时通知权限，无法保证横幅和声音提醒，请在系统通知设置中授予完整权限"
            }
            Self::Granted => "",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationPayload {
    pub title: String,
    pub body: String,
}

impl NotificationPayload {
    pub fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
        }
    }
}

trait NotificationBackend {
    async fn permission_state(&self) -> Result<PermissionState, String>;
    async fn request_permission(&self) -> Result<PermissionState, String>;
    async fn send(&self, identifier: &str, payload: &NotificationPayload) -> Result<(), String>;
}

struct SystemNotificationBackend;

impl NotificationBackend for SystemNotificationBackend {
    async fn permission_state(&self) -> Result<PermissionState, String> {
        platform::permission_state().await
    }

    async fn request_permission(&self) -> Result<PermissionState, String> {
        platform::request_permission().await
    }

    async fn send(&self, identifier: &str, payload: &NotificationPayload) -> Result<(), String> {
        platform::send(identifier, payload).await
    }
}

pub fn initialize() {
    platform::initialize();
}

pub async fn permission_state() -> Result<PermissionState, String> {
    SystemNotificationBackend.permission_state().await
}

pub async fn ensure_permission() -> Result<PermissionState, String> {
    ensure_permission_with(&SystemNotificationBackend).await
}

pub async fn send_after_permission(payload: &NotificationPayload) -> Result<(), String> {
    send_after_permission_with(&SystemNotificationBackend, payload).await
}

pub async fn send_if_authorized(payload: &NotificationPayload) -> Result<bool, String> {
    send_if_authorized_with(&SystemNotificationBackend, payload).await
}

async fn ensure_permission_with<B: NotificationBackend>(
    backend: &B,
) -> Result<PermissionState, String> {
    let current = backend.permission_state().await?;
    if current.needs_request() {
        backend.request_permission().await
    } else {
        Ok(current)
    }
}

async fn send_after_permission_with<B: NotificationBackend>(
    backend: &B,
    payload: &NotificationPayload,
) -> Result<(), String> {
    let permission = ensure_permission_with(backend).await?;
    if !permission.is_granted() {
        return Err(permission.unavailable_message().into());
    }
    backend.send(&next_identifier(), payload).await
}

async fn send_if_authorized_with<B: NotificationBackend>(
    backend: &B,
    payload: &NotificationPayload,
) -> Result<bool, String> {
    if !backend.permission_state().await?.is_granted() {
        return Ok(false);
    }
    backend.send(&next_identifier(), payload).await?;
    Ok(true)
}

fn next_identifier() -> String {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let sequence = NEXT_NOTIFICATION_ID.fetch_add(1, Ordering::Relaxed);
    format!("com.flyingkang.quotalightforcodex.{timestamp}.{sequence}")
}

fn permission_from_native_settings(
    authorization_code: isize,
    alert_setting_code: isize,
    alert_style_code: isize,
    sound_setting_code: isize,
) -> Result<PermissionState, String> {
    match authorization_code {
        0 => Ok(PermissionState::Prompt),
        1 => Ok(PermissionState::Denied),
        2 if alert_setting_code != 2 || alert_style_code == 0 => {
            Ok(PermissionState::AlertsDisabled)
        }
        2 if sound_setting_code != 2 => Ok(PermissionState::SoundDisabled),
        2 => Ok(PermissionState::Granted),
        3 => Ok(PermissionState::Provisional),
        4 => Ok(PermissionState::Limited),
        other => Err(format!("macOS 返回了未知的通知权限状态：{other}")),
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ptr::NonNull;
    use std::sync::{Arc, Mutex, Once};

    use block2::{DynBlock, RcBlock};
    use objc2::rc::Retained;
    use objc2::runtime::{Bool, ProtocolObject};
    use objc2::{define_class, extern_methods, AnyThread};
    use objc2_foundation::{NSError, NSObject, NSObjectProtocol, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNMutableNotificationContent, UNNotification,
        UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationSettings,
        UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };
    use tokio::sync::oneshot;

    use super::{permission_from_native_settings, NotificationPayload, PermissionState};

    static DELEGATE_INIT: Once = Once::new();

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and this class has no ivars.
        #[unsafe(super(NSObject))]
        #[thread_kind = AnyThread]
        #[name = "CodexQuotaNotificationDelegate"]
        struct NotificationDelegate;

        // SAFETY: NSObjectProtocol has no additional implementation requirements.
        unsafe impl NSObjectProtocol for NotificationDelegate {}

        // SAFETY: The method signature matches UNUserNotificationCenterDelegate exactly.
        unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn will_present_notification(
                &self,
                _center: &UNUserNotificationCenter,
                _notification: &UNNotification,
                completion_handler: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                completion_handler.call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List
                    | UNNotificationPresentationOptions::Sound,));
            }
        }
    );

    impl NotificationDelegate {
        extern_methods!(
            #[unsafe(method(new))]
            fn new() -> Retained<Self>;
        );
    }

    pub fn initialize() {
        DELEGATE_INIT.call_once(|| {
            let center = UNUserNotificationCenter::currentNotificationCenter();
            let delegate = NotificationDelegate::new();
            center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));

            // UNUserNotificationCenter keeps a weak delegate. The delegate is intentionally
            // process-lifetime so foreground notifications always have a live handler.
            std::mem::forget(delegate);
        });
    }

    pub async fn permission_state() -> Result<PermissionState, String> {
        let (sender, receiver) = oneshot::channel();
        let sender = Arc::new(Mutex::new(Some(sender)));
        {
            let sender = Arc::clone(&sender);
            let completion = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
                // SAFETY: Apple guarantees a non-null UNNotificationSettings for this callback.
                let settings = unsafe { settings.as_ref() };
                complete(
                    &sender,
                    permission_from_native_settings(
                        settings.authorizationStatus().0,
                        settings.alertSetting().0,
                        settings.alertStyle().0,
                        settings.soundSetting().0,
                    ),
                );
            });
            UNUserNotificationCenter::currentNotificationCenter()
                .getNotificationSettingsWithCompletionHandler(&completion);
        }
        receiver
            .await
            .map_err(|_| "读取 macOS 通知权限时回调已取消".to_string())?
    }

    pub async fn request_permission() -> Result<PermissionState, String> {
        let (sender, receiver) = oneshot::channel();
        let sender = Arc::new(Mutex::new(Some(sender)));
        {
            let sender = Arc::clone(&sender);
            let completion = RcBlock::new(move |granted: Bool, error: *mut NSError| {
                let result = match error_message(error) {
                    Some(message) => Err(format!("请求 macOS 通知权限失败：{message}")),
                    None if granted.as_bool() => Ok(PermissionState::Granted),
                    None => Ok(PermissionState::Denied),
                };
                complete(&sender, result);
            });
            UNUserNotificationCenter::currentNotificationCenter()
                .requestAuthorizationWithOptions_completionHandler(
                    UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
                    &completion,
                );
        }
        let granted = receiver
            .await
            .map_err(|_| "请求 macOS 通知权限时回调已取消".to_string())??;
        if granted.is_granted() {
            permission_state().await
        } else {
            Ok(granted)
        }
    }

    pub async fn send(identifier: &str, payload: &NotificationPayload) -> Result<(), String> {
        if payload.title.trim().is_empty() || payload.body.trim().is_empty() {
            return Err("通知标题和正文不能为空".into());
        }

        let (sender, receiver) = oneshot::channel();
        let sender = Arc::new(Mutex::new(Some(sender)));
        {
            let title = NSString::from_str(&payload.title);
            let body = NSString::from_str(&payload.body);
            let identifier = NSString::from_str(identifier);
            let content = UNMutableNotificationContent::new();
            content.setTitle(&title);
            content.setBody(&body);
            content.setSound(Some(&UNNotificationSound::defaultSound()));
            let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
                &identifier,
                &content,
                None,
            );
            let sender = Arc::clone(&sender);
            let completion = RcBlock::new(move |error: *mut NSError| {
                let result = match error_message(error) {
                    Some(message) => Err(format!("macOS 拒绝了通知请求：{message}")),
                    None => Ok(()),
                };
                complete(&sender, result);
            });
            UNUserNotificationCenter::currentNotificationCenter()
                .addNotificationRequest_withCompletionHandler(&request, Some(&completion));
        }
        receiver
            .await
            .map_err(|_| "发送 macOS 通知时回调已取消".to_string())?
    }

    fn error_message(error: *mut NSError) -> Option<String> {
        NonNull::new(error).map(|error| {
            // SAFETY: NSError is valid for the duration of the completion callback.
            unsafe { error.as_ref() }.localizedDescription().to_string()
        })
    }

    fn complete<T>(sender: &Arc<Mutex<Option<oneshot::Sender<T>>>>, value: T) {
        let mut guard = sender
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(sender) = guard.take() {
            let _ = sender.send(value);
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::{NotificationPayload, PermissionState};

    const UNSUPPORTED: &str = "系统通知目前仅支持 macOS";

    pub fn initialize() {}

    pub async fn permission_state() -> Result<PermissionState, String> {
        Err(UNSUPPORTED.into())
    }

    pub async fn request_permission() -> Result<PermissionState, String> {
        Err(UNSUPPORTED.into())
    }

    pub async fn send(_identifier: &str, _payload: &NotificationPayload) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use super::*;

    struct FakeBackend {
        permission: Result<PermissionState, String>,
        requested: Result<PermissionState, String>,
        send_result: Result<(), String>,
        request_count: AtomicUsize,
        sent: Mutex<Vec<NotificationPayload>>,
    }

    impl FakeBackend {
        fn new(permission: PermissionState) -> Self {
            Self {
                permission: Ok(permission),
                requested: Ok(PermissionState::Granted),
                send_result: Ok(()),
                request_count: AtomicUsize::new(0),
                sent: Mutex::new(Vec::new()),
            }
        }

        fn sent_count(&self) -> usize {
            self.sent.lock().unwrap().len()
        }
    }

    impl NotificationBackend for FakeBackend {
        async fn permission_state(&self) -> Result<PermissionState, String> {
            self.permission.clone()
        }

        async fn request_permission(&self) -> Result<PermissionState, String> {
            self.request_count.fetch_add(1, Ordering::Relaxed);
            self.requested.clone()
        }

        async fn send(
            &self,
            _identifier: &str,
            payload: &NotificationPayload,
        ) -> Result<(), String> {
            if self.send_result.is_ok() {
                self.sent.lock().unwrap().push(payload.clone());
            }
            self.send_result.clone()
        }
    }

    fn payload() -> NotificationPayload {
        NotificationPayload::new("测试标题", "测试正文")
    }

    #[tokio::test]
    async fn granted_permission_sends_without_requesting_again() {
        let backend = FakeBackend::new(PermissionState::Granted);

        send_after_permission_with(&backend, &payload())
            .await
            .unwrap();

        assert_eq!(backend.request_count.load(Ordering::Relaxed), 0);
        assert_eq!(backend.sent_count(), 1);
    }

    #[tokio::test]
    async fn prompt_requests_permission_before_sending() {
        let backend = FakeBackend::new(PermissionState::Prompt);

        send_after_permission_with(&backend, &payload())
            .await
            .unwrap();

        assert_eq!(backend.request_count.load(Ordering::Relaxed), 1);
        assert_eq!(backend.sent_count(), 1);
    }

    #[tokio::test]
    async fn denied_permission_never_sends_and_returns_actionable_error() {
        for mut backend in [
            FakeBackend::new(PermissionState::Denied),
            FakeBackend::new(PermissionState::Prompt),
        ] {
            backend.requested = Ok(PermissionState::Denied);
            let error = send_after_permission_with(&backend, &payload())
                .await
                .unwrap_err();
            assert!(error.contains("系统设置 → 通知 → Quota Light for Codex"));
            assert_eq!(backend.sent_count(), 0);
        }
    }

    #[tokio::test]
    async fn incomplete_system_settings_never_report_a_successful_alarm() {
        for (permission, expected_message) in [
            (PermissionState::AlertsDisabled, "提醒样式"),
            (PermissionState::SoundDisabled, "播放通知声音"),
            (PermissionState::Limited, "临时通知权限"),
        ] {
            let backend = FakeBackend::new(permission);
            let error = send_after_permission_with(&backend, &payload())
                .await
                .unwrap_err();
            assert!(
                error.contains(expected_message),
                "unexpected error: {error}"
            );
            assert_eq!(backend.sent_count(), 0);
        }

        let mut provisional = FakeBackend::new(PermissionState::Provisional);
        provisional.requested = Ok(PermissionState::Provisional);
        let error = send_after_permission_with(&provisional, &payload())
            .await
            .unwrap_err();
        assert!(error.contains("静默通知"));
        assert_eq!(provisional.request_count.load(Ordering::Relaxed), 1);
        assert_eq!(provisional.sent_count(), 0);
    }

    #[tokio::test]
    async fn query_request_and_delivery_failures_are_propagated() {
        let mut query_failure = FakeBackend::new(PermissionState::Granted);
        query_failure.permission = Err("查询失败".into());
        assert_eq!(
            send_after_permission_with(&query_failure, &payload())
                .await
                .unwrap_err(),
            "查询失败"
        );
        assert_eq!(query_failure.sent_count(), 0);

        let mut request_failure = FakeBackend::new(PermissionState::Prompt);
        request_failure.requested = Err("请求失败".into());
        assert_eq!(
            send_after_permission_with(&request_failure, &payload())
                .await
                .unwrap_err(),
            "请求失败"
        );
        assert_eq!(request_failure.sent_count(), 0);

        let mut send_failure = FakeBackend::new(PermissionState::Granted);
        send_failure.send_result = Err("投递失败".into());
        assert_eq!(
            send_after_permission_with(&send_failure, &payload())
                .await
                .unwrap_err(),
            "投递失败"
        );
        assert_eq!(send_failure.sent_count(), 0);
    }

    #[tokio::test]
    async fn background_send_only_succeeds_after_os_accepts_request() {
        let denied = FakeBackend::new(PermissionState::Denied);
        assert!(!send_if_authorized_with(&denied, &payload()).await.unwrap());
        assert_eq!(denied.sent_count(), 0);

        let mut failed = FakeBackend::new(PermissionState::Granted);
        failed.send_result = Err("暂时失败".into());
        assert!(send_if_authorized_with(&failed, &payload()).await.is_err());
        assert_eq!(failed.sent_count(), 0);

        let granted = FakeBackend::new(PermissionState::Granted);
        assert!(send_if_authorized_with(&granted, &payload()).await.unwrap());
        assert_eq!(granted.sent_count(), 1);
    }

    #[test]
    fn native_settings_map_without_false_grants() {
        assert_eq!(
            permission_from_native_settings(0, 0, 0, 0).unwrap(),
            PermissionState::Prompt
        );
        assert_eq!(
            permission_from_native_settings(1, 0, 0, 0).unwrap(),
            PermissionState::Denied
        );
        assert_eq!(
            permission_from_native_settings(2, 2, 1, 2).unwrap(),
            PermissionState::Granted
        );
        assert_eq!(
            permission_from_native_settings(2, 2, 2, 2).unwrap(),
            PermissionState::Granted
        );
        assert_eq!(
            permission_from_native_settings(2, 1, 1, 2).unwrap(),
            PermissionState::AlertsDisabled
        );
        assert_eq!(
            permission_from_native_settings(2, 2, 0, 2).unwrap(),
            PermissionState::AlertsDisabled
        );
        assert_eq!(
            permission_from_native_settings(2, 2, 1, 1).unwrap(),
            PermissionState::SoundDisabled
        );
        assert_eq!(
            permission_from_native_settings(3, 2, 1, 2).unwrap(),
            PermissionState::Provisional
        );
        assert_eq!(
            permission_from_native_settings(4, 2, 1, 2).unwrap(),
            PermissionState::Limited
        );
        assert!(permission_from_native_settings(99, 2, 1, 2).is_err());
    }
}
