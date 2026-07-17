use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[cfg(target_os = "macos")]
use std::{
    ffi::{CStr, OsStr},
    mem::MaybeUninit,
    os::unix::ffi::OsStrExt,
    ptr,
};

use serde_json::{json, Map, Value};
use tauri::{image::Image, menu::MenuItem, tray::TrayIcon, AppHandle, Emitter, Manager};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::mpsc,
    time::{sleep, timeout},
};

use crate::{
    app_state::{AppRuntime, MonitorCommand},
    domain::{
        overall_light, AlertEvent, AlertMemory, ConnectionStatus, DashboardState, LightLevel,
    },
    i18n::Locale,
    notifications::{self, NotificationPayload},
    persistence::save_alert_memory,
    protocol::{extract_limits, AccountResult, RateLimitsResult},
};

const RPC_TIMEOUT: Duration = Duration::from_secs(20);
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct TrayStatusMenuItem(pub MenuItem<tauri::Wry>);

pub fn spawn_monitor(
    app: AppHandle,
    runtime: AppRuntime,
    refresh_rx: mpsc::Receiver<MonitorCommand>,
    alert_memory: AlertMemory,
) {
    tauri::async_runtime::spawn(async move {
        monitor_forever(app, runtime, refresh_rx, alert_memory).await;
    });
}

async fn monitor_forever(
    app: AppHandle,
    runtime: AppRuntime,
    mut refresh_rx: mpsc::Receiver<MonitorCommand>,
    mut alert_memory: AlertMemory,
) {
    let mut backoff_seconds = 2_u64;
    loop {
        let settings = runtime.settings.read().await.clone();
        let path = match resolve_codex_path(settings.codex_path.as_deref()) {
            Ok(path) => path,
            Err(error) => {
                set_error(&app, &runtime, error, None).await;
                wait_before_retry(&mut refresh_rx, backoff_seconds).await;
                backoff_seconds = (backoff_seconds * 2).min(60);
                continue;
            }
        };

        set_connecting(&app, &runtime, &path).await;
        match CodexClient::connect(&path).await {
            Ok(mut client) => {
                backoff_seconds = 2;
                match run_connected(
                    &app,
                    &runtime,
                    &mut client,
                    &mut refresh_rx,
                    &mut alert_memory,
                    &path,
                )
                .await
                {
                    Ok(ConnectedExit::Reconnect) => continue,
                    Err(error) => set_error(&app, &runtime, error, Some(&path)).await,
                }
            }
            Err(error) => {
                set_error(&app, &runtime, error, Some(&path)).await;
            }
        }

        wait_before_retry(&mut refresh_rx, backoff_seconds).await;
        backoff_seconds = (backoff_seconds * 2).min(60);
    }
}

async fn wait_before_retry(refresh_rx: &mut mpsc::Receiver<MonitorCommand>, seconds: u64) {
    tokio::select! {
        _ = sleep(Duration::from_secs(seconds)) => {},
        _ = refresh_rx.recv() => {},
    }
}

async fn run_connected(
    app: &AppHandle,
    runtime: &AppRuntime,
    client: &mut CodexClient,
    refresh_rx: &mut mpsc::Receiver<MonitorCommand>,
    alert_memory: &mut AlertMemory,
    path: &Path,
) -> Result<ConnectedExit, String> {
    let account_value = client
        .request("account/read", Some(json!({ "refreshToken": false })))
        .await?;
    if client.take_reconnect_requested() {
        return Ok(ConnectedExit::Reconnect);
    }
    let account: AccountResult = serde_json::from_value(account_value)
        .map_err(|error| format!("账号响应格式错误：{error}"))?;
    let Some(account_info) = account.account else {
        let message = if account.requires_openai_auth {
            "Codex 尚未登录。请先在终端运行 codex 并使用 ChatGPT 登录"
        } else {
            "当前 Codex provider 没有可用于额度查询的 ChatGPT 账号"
        };
        return Err(message.into());
    };
    if account_info.kind != "chatgpt" {
        return Err("当前 Codex 不是 ChatGPT 登录，无法读取 5 小时/一周额度".into());
    }

    refresh_limits(app, runtime, client, alert_memory, path).await?;
    if client.take_reconnect_requested() {
        return Ok(ConnectedExit::Reconnect);
    }

    loop {
        let poll_seconds = runtime.settings.read().await.poll_interval_seconds;
        tokio::select! {
            _ = sleep(Duration::from_secs(poll_seconds)) => {},
            command = refresh_rx.recv() => {
                if command == Some(MonitorCommand::Reconnect) {
                    return Ok(ConnectedExit::Reconnect);
                }
            },
            incoming = client.next_message() => {
                let incoming = incoming?;
                let method = incoming
                    .get("method")
                    .and_then(Value::as_str);
                match method {
                    Some("account/rateLimits/updated") => {},
                    Some("account/updated") => return Ok(ConnectedExit::Reconnect),
                    _ => continue,
                }
            }
        }
        refresh_limits(app, runtime, client, alert_memory, path).await?;
        if client.take_reconnect_requested() {
            return Ok(ConnectedExit::Reconnect);
        }
    }
}

enum ConnectedExit {
    Reconnect,
}

async fn refresh_limits(
    app: &AppHandle,
    runtime: &AppRuntime,
    client: &mut CodexClient,
    alert_memory: &mut AlertMemory,
    path: &Path,
) -> Result<(), String> {
    let value = client.request("account/rateLimits/read", None).await?;
    let response: RateLimitsResult =
        serde_json::from_value(value).map_err(|error| format!("额度响应格式错误：{error}"))?;
    let settings = runtime.settings.read().await.clone();
    let limits = extract_limits(&response, &settings)?;

    let warning = match (limits.five_hour.is_some(), limits.weekly.is_some()) {
        (false, false) => Some("Codex 未返回 5 小时或一周额度窗口".to_string()),
        (false, true) => Some("Codex 未返回 5 小时额度窗口".to_string()),
        (true, false) => Some("Codex 未返回一周额度窗口".to_string()),
        (true, true) => None,
    };
    let light = overall_light(limits.five_hour.as_ref(), limits.weekly.as_ref());
    let dashboard = DashboardState {
        connection: ConnectionStatus::Online,
        light,
        five_hour: limits.five_hour,
        weekly: limits.weekly,
        updated_at: Some(now_epoch_seconds()),
        error: warning,
        codex_path: Some(path.to_string_lossy().into_owned()),
    };

    publish_state(app, runtime, dashboard.clone()).await;

    let events = alert_memory.pending_events(&dashboard);
    if !events.is_empty()
        && settings.notifications_enabled
        && send_alert_notification(&events).await
    {
        alert_memory.mark_delivered(&events);
    }
    if let Err(error) = save_alert_memory(app, alert_memory) {
        let mut warning_state = dashboard;
        let persistence_warning = format!("提醒去重状态保存失败：{error}");
        warning_state.error = Some(match warning_state.error.take() {
            Some(existing) => format!("{existing}；{persistence_warning}"),
            None => persistence_warning,
        });
        publish_state(app, runtime, warning_state).await;
    }
    Ok(())
}

async fn send_alert_notification(events: &[AlertEvent]) -> bool {
    let payload = alert_notification_payload(events);
    notifications::send_if_authorized(&payload)
        .await
        .unwrap_or(false)
}

fn alert_notification_payload(events: &[AlertEvent]) -> NotificationPayload {
    let locale = Locale::from_env();
    localized_alert_notification_payload(events, locale)
}

fn localized_alert_notification_payload(
    events: &[AlertEvent],
    locale: Locale,
) -> NotificationPayload {
    let is_red = events.iter().any(|event| event.level == LightLevel::Red);
    let title = locale.alert_title(is_red);
    let body = events
        .iter()
        .map(|event| locale.alert_body_item(event.kind, event.remaining_percent))
        .collect::<Vec<_>>()
        .join(locale.list_separator());
    NotificationPayload::new(title, body)
}

async fn set_connecting(app: &AppHandle, runtime: &AppRuntime, path: &Path) {
    let mut state = runtime.dashboard.read().await.clone();
    state.connection = ConnectionStatus::Connecting;
    state.light = LightLevel::Gray;
    state.error = None;
    state.codex_path = Some(path.to_string_lossy().into_owned());
    publish_state(app, runtime, state).await;
}

async fn set_error(app: &AppHandle, runtime: &AppRuntime, error: String, path: Option<&Path>) {
    let mut state = runtime.dashboard.read().await.clone();
    state.connection = ConnectionStatus::Error;
    state.light = LightLevel::Gray;
    state.error = Some(error);
    if let Some(path) = path {
        state.codex_path = Some(path.to_string_lossy().into_owned());
    }
    publish_state(app, runtime, state).await;
}

async fn publish_state(app: &AppHandle, runtime: &AppRuntime, state: DashboardState) {
    *runtime.dashboard.write().await = state.clone();
    update_tray(app, &state);
    let _ = app.emit("quota-state", &state);
}

fn update_tray(app: &AppHandle, state: &DashboardState) {
    let Some(tray) = app.tray_by_id("quota") else {
        return;
    };
    let locale = Locale::from_env();
    let title = tray_status_title(state, locale);
    let tooltip = state
        .error
        .clone()
        .unwrap_or_else(|| match state.connection {
            ConnectionStatus::Online if title != "Codex —" => format!("Codex · {title}"),
            ConnectionStatus::Online => locale.quota_normal().into(),
            ConnectionStatus::Connecting => locale.connecting().into(),
            _ => locale.quota_unavailable().into(),
        });
    if let Some(status_item) = app.try_state::<TrayStatusMenuItem>() {
        let _ = status_item.0.set_text(&title);
    }
    let _ = tray.set_title(Some(&title));
    let _ = tray.set_tooltip(Some(tooltip));
    set_tray_icon(&tray, state);
}

fn tray_status_title(state: &DashboardState, locale: Locale) -> String {
    match (state.five_hour.as_ref(), state.weekly.as_ref()) {
        (Some(five), Some(week)) if state.light != LightLevel::Gray => {
            let five_value = if five.is_unlimited {
                locale.unlimited_short().to_string()
            } else {
                format!("{}%", five.remaining_percent)
            };
            format!(
                "5h {} · {} {}%",
                five_value,
                locale.weekly_short(),
                week.remaining_percent
            )
        }
        _ => "Codex —".to_string(),
    }
}

fn set_tray_icon(tray: &TrayIcon, state: &DashboardState) {
    #[cfg(target_os = "macos")]
    let _ = tray.set_icon_with_as_template(Some(make_tray_icon(state.light)), false);
    #[cfg(windows)]
    let _ = tray.set_icon(Some(make_windows_tray_icon(
        state.light,
        tray_icon_metric(state),
    )));
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = tray.set_icon(Some(make_tray_icon(state.light)));
}

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayIconMetric {
    Percent(u8),
    Unlimited,
    Unavailable,
}

#[cfg(any(windows, test))]
fn tray_icon_metric(state: &DashboardState) -> TrayIconMetric {
    if state.connection != ConnectionStatus::Online || state.light == LightLevel::Gray {
        return TrayIconMetric::Unavailable;
    }

    let windows = [state.five_hour.as_ref(), state.weekly.as_ref()];
    let lowest = windows
        .iter()
        .flatten()
        .filter(|quota| !quota.is_unlimited)
        .map(|quota| quota.remaining_percent.clamp(0, 100) as u8)
        .min();
    match lowest {
        Some(percent) => TrayIconMetric::Percent(percent),
        None if windows.iter().flatten().any(|quota| quota.is_unlimited) => {
            TrayIconMetric::Unlimited
        }
        None => TrayIconMetric::Unavailable,
    }
}

pub fn make_tray_icon(level: LightLevel) -> Image<'static> {
    make_tray_icon_with_metric(level, None)
}

#[cfg(any(windows, test))]
fn make_windows_tray_icon(level: LightLevel, metric: TrayIconMetric) -> Image<'static> {
    make_tray_icon_with_metric(level, Some(metric))
}

fn make_tray_icon_with_metric(level: LightLevel, metric: Option<TrayIconMetric>) -> Image<'static> {
    let color = match level {
        LightLevel::Gray => [142, 142, 147, 255],
        LightLevel::Green => [48, 209, 88, 255],
        LightLevel::Yellow => [255, 204, 0, 255],
        LightLevel::Red => [255, 69, 58, 255],
    };
    let size = 36_u32;
    let center = (size as f32 - 1.0) / 2.0;
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let distance = (dx * dx + dy * dy).sqrt();
            let alpha = if distance <= 13.5 {
                255
            } else if distance <= 15.5 {
                ((15.5 - distance) / 2.0 * 255.0) as u8
            } else {
                0
            };
            pixels.extend_from_slice(&[
                color[0],
                color[1],
                color[2],
                ((color[3] as u16 * alpha as u16) / 255) as u8,
            ]);
        }
    }

    if let Some(metric) = metric {
        let text_color = if level == LightLevel::Yellow {
            [42, 35, 0, 255]
        } else {
            [255, 255, 255, 255]
        };
        match metric {
            TrayIconMetric::Percent(percent) => draw_number(&mut pixels, size, percent, text_color),
            TrayIconMetric::Unlimited => draw_infinity(&mut pixels, size, text_color),
            TrayIconMetric::Unavailable => draw_dash(&mut pixels, size, text_color),
        }
    }
    Image::new_owned(pixels, size, size)
}

fn draw_number(pixels: &mut [u8], size: u32, number: u8, color: [u8; 4]) {
    const DIGITS: [[u8; 5]; 10] = [
        [0b111, 0b101, 0b101, 0b101, 0b111],
        [0b010, 0b110, 0b010, 0b010, 0b111],
        [0b111, 0b001, 0b111, 0b100, 0b111],
        [0b111, 0b001, 0b111, 0b001, 0b111],
        [0b101, 0b101, 0b111, 0b001, 0b001],
        [0b111, 0b100, 0b111, 0b001, 0b111],
        [0b111, 0b100, 0b111, 0b101, 0b111],
        [0b111, 0b001, 0b010, 0b010, 0b010],
        [0b111, 0b101, 0b111, 0b101, 0b111],
        [0b111, 0b101, 0b111, 0b001, 0b111],
    ];

    let digits: Vec<_> = number.min(100).to_string().bytes().collect();
    let scale = match digits.len() {
        1 => 5,
        2 => 4,
        _ => 3,
    };
    let gap = if digits.len() >= 3 { 1 } else { 2 };
    let width = digits.len() as u32 * 3 * scale + (digits.len() as u32 - 1) * gap;
    let height = 5 * scale;
    let start_x = (size - width) / 2;
    let start_y = (size - height) / 2;

    for (index, digit) in digits.into_iter().enumerate() {
        let pattern = DIGITS[(digit - b'0') as usize];
        let x = start_x + index as u32 * (3 * scale + gap);
        draw_bitmap(pixels, size, x, start_y, scale, &pattern, 3, color);
    }
}

fn draw_infinity(pixels: &mut [u8], size: u32, color: [u8; 4]) {
    const INFINITY: [u8; 4] = [0b0110110, 0b1001001, 0b1001001, 0b0110110];
    draw_bitmap(pixels, size, 7, 12, 3, &INFINITY, 7, color);
}

fn draw_dash(pixels: &mut [u8], size: u32, color: [u8; 4]) {
    draw_rect(pixels, size, 10, 16, 16, 4, color);
}

#[allow(clippy::too_many_arguments)]
fn draw_bitmap(
    pixels: &mut [u8],
    size: u32,
    x: u32,
    y: u32,
    scale: u32,
    rows: &[u8],
    columns: u32,
    color: [u8; 4],
) {
    for (row, bits) in rows.iter().enumerate() {
        for column in 0..columns {
            if bits & (1 << (columns - column - 1)) != 0 {
                draw_rect(
                    pixels,
                    size,
                    x + column * scale,
                    y + row as u32 * scale,
                    scale,
                    scale,
                    color,
                );
            }
        }
    }
}

fn draw_rect(
    pixels: &mut [u8],
    size: u32,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    color: [u8; 4],
) {
    for py in y..(y + height).min(size) {
        for px in x..(x + width).min(size) {
            let index = ((py * size + px) * 4) as usize;
            pixels[index..index + 4].copy_from_slice(&color);
        }
    }
}

pub fn resolve_codex_path(configured: Option<&str>) -> Result<PathBuf, String> {
    if let Some(configured) = configured {
        let candidate = PathBuf::from(configured);
        let candidates = configured_codex_candidates(&candidate, cfg!(windows));
        for candidate in &candidates {
            if candidate.is_file() && (!cfg!(windows) || is_supported_windows_launcher(candidate)) {
                return Ok(candidate.clone());
            }
        }
        if cfg!(windows)
            && (candidate.is_file() || candidates.iter().any(|candidate| candidate.is_file()))
        {
            return Err("Windows 下的 Codex 路径必须指向 codex.exe、codex.cmd 或 codex.bat".into());
        }
        return Err(format!("设置的 Codex 路径不存在：{}", candidate.display()));
    }

    #[cfg(target_os = "macos")]
    let home = macos_login_home_dir().or_else(|| std::env::var_os("HOME").map(PathBuf::from));
    #[cfg(target_os = "macos")]
    for path in macos_codex_candidates(home.as_deref()) {
        if path.is_file() {
            return Ok(path);
        }
    }

    #[cfg(windows)]
    for directory in [
        std::env::var_os("APPDATA").map(|path| PathBuf::from(path).join("npm")),
        std::env::var_os("LOCALAPPDATA").map(|path| PathBuf::from(path).join("npm")),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(path) = find_codex_in_directory(&directory, true) {
            return Ok(path);
        }
    }

    if let Some(paths) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&paths) {
            if let Some(path) = find_codex_in_directory(&directory, cfg!(windows)) {
                return Ok(path);
            }
        }
    }
    Err("找不到 codex。请先安装 Codex CLI，或在设置中填写路径".into())
}

#[cfg(target_os = "macos")]
fn macos_codex_candidates(home: Option<&Path>) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(home) = home {
        candidates.push(home.join(".local/bin/codex"));
    }
    candidates.extend([
        PathBuf::from("/opt/homebrew/bin/codex"),
        PathBuf::from("/usr/local/bin/codex"),
    ]);
    candidates
}

fn configured_codex_candidates(path: &Path, windows: bool) -> Vec<PathBuf> {
    if windows && path.extension().is_none() {
        return ["exe", "cmd", "bat"]
            .into_iter()
            .map(|extension| path.with_extension(extension))
            .collect();
    }
    vec![path.to_path_buf()]
}

fn codex_candidate_names(windows: bool) -> &'static [&'static str] {
    if windows {
        &["codex.exe", "codex.cmd", "codex.bat"]
    } else {
        &["codex"]
    }
}

fn find_codex_in_directory(directory: &Path, windows: bool) -> Option<PathBuf> {
    codex_candidate_names(windows)
        .iter()
        .map(|name| directory.join(name))
        .find(|candidate| candidate.is_file())
}

fn is_supported_windows_launcher(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["exe", "cmd", "bat"]
                .iter()
                .any(|supported| extension.eq_ignore_ascii_case(supported))
        })
}

#[cfg(any(windows, test))]
fn is_windows_command_script(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("cmd") || extension.eq_ignore_ascii_case("bat")
        })
}

fn now_epoch_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

struct CodexClient {
    _child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    next_id: i64,
    signals: ServerSignals,
}

impl CodexClient {
    async fn connect(path: &Path) -> Result<Self, String> {
        let mut command = codex_app_server_command(path);
        command.env("PATH", codex_child_path(path));
        #[cfg(target_os = "macos")]
        if let Some(codex_home) = macos_codex_home() {
            command.env("CODEX_HOME", codex_home);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| format!("无法启动 codex app-server：{error}"))?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "无法连接 codex app-server 输入".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "无法连接 codex app-server 输出".to_string())?;
        if let Some(stderr) = child.stderr.take() {
            tauri::async_runtime::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(_line)) = lines.next_line().await {}
            });
        }

        let mut client = Self {
            _child: child,
            stdin,
            lines: BufReader::new(stdout).lines(),
            next_id: 1,
            signals: ServerSignals::default(),
        };
        client
            .request(
                "initialize",
                Some(json!({
                    "clientInfo": {
                        "name": "codex_quota",
                        "title": "Quota Light for Codex",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                })),
            )
            .await?;
        client.notify("initialized").await?;
        Ok(client)
    }

    async fn request(&mut self, method: &str, params: Option<Value>) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let mut request = Map::from_iter([
            ("method".to_string(), Value::String(method.to_string())),
            ("id".to_string(), Value::Number(id.into())),
        ]);
        if let Some(params) = params {
            request.insert("params".to_string(), params);
        }
        self.write(Value::Object(request)).await?;

        timeout(RPC_TIMEOUT, async {
            loop {
                let message = self.next_message().await?;
                self.signals.observe(&message);
                if message.get("id").and_then(Value::as_i64) != Some(id) {
                    continue;
                }
                if let Some(error) = message.get("error") {
                    let code = error.get("code").and_then(Value::as_i64).unwrap_or(-1);
                    let message = error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("未知错误");
                    return Err(format!("Codex RPC {code}：{message}"));
                }
                return message
                    .get("result")
                    .cloned()
                    .ok_or_else(|| "Codex RPC 响应缺少 result".to_string());
            }
        })
        .await
        .map_err(|_| format!("Codex RPC {method} 超时"))?
    }

    async fn notify(&mut self, method: &str) -> Result<(), String> {
        self.write(json!({ "method": method })).await
    }

    async fn write(&mut self, value: Value) -> Result<(), String> {
        let mut bytes = serde_json::to_vec(&value).map_err(|error| error.to_string())?;
        bytes.push(b'\n');
        self.stdin
            .write_all(&bytes)
            .await
            .map_err(|error| format!("写入 codex app-server 失败：{error}"))?;
        self.stdin
            .flush()
            .await
            .map_err(|error| format!("刷新 codex app-server 输入失败：{error}"))
    }

    async fn next_message(&mut self) -> Result<Value, String> {
        loop {
            let line = self
                .lines
                .next_line()
                .await
                .map_err(|error| format!("读取 codex app-server 失败：{error}"))?
                .ok_or_else(|| "codex app-server 已退出".to_string())?;
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str(&line) {
                Ok(message) => return Ok(message),
                Err(_) => continue,
            }
        }
    }

    fn take_reconnect_requested(&mut self) -> bool {
        self.signals.take_reconnect_requested()
    }
}

fn codex_app_server_command(path: &Path) -> Command {
    #[cfg(windows)]
    if is_windows_command_script(path) {
        let shell = std::env::var_os("COMSPEC").unwrap_or_else(|| OsString::from("cmd.exe"));
        let mut command = Command::new(shell);
        command.args(["/D", "/S", "/C"]);
        command.raw_arg(windows_cmd_app_server_line(path));
        command.creation_flags(CREATE_NO_WINDOW);
        return command;
    }

    let mut command = Command::new(path);
    command.args(["app-server", "--listen", "stdio://"]);
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

#[cfg(any(windows, test))]
fn windows_cmd_app_server_line(path: &Path) -> OsString {
    let mut line = OsString::from("\"\"");
    line.push(path.as_os_str());
    line.push("\" app-server --listen stdio://\"");
    line
}

#[derive(Default)]
struct ServerSignals {
    reconnect_requested: bool,
}

impl ServerSignals {
    fn observe(&mut self, message: &Value) {
        if message.get("method").and_then(Value::as_str) == Some("account/updated") {
            self.reconnect_requested = true;
        }
    }

    fn take_reconnect_requested(&mut self) -> bool {
        std::mem::take(&mut self.reconnect_requested)
    }
}

fn codex_child_path(codex_path: &Path) -> OsString {
    let mut entries: Vec<PathBuf> = Vec::new();
    if let Some(parent) = codex_path.parent() {
        entries.push(parent.to_path_buf());
    }

    #[cfg(target_os = "macos")]
    for path in [
        "/opt/homebrew/bin",
        "/opt/homebrew/sbin",
        "/usr/local/bin",
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
    ] {
        let path = PathBuf::from(path);
        if !entries.contains(&path) {
            entries.push(path);
        }
    }

    if let Some(paths) = std::env::var_os("PATH") {
        for path in std::env::split_paths(&paths) {
            if !entries.contains(&path) {
                entries.push(path);
            }
        }
    }
    std::env::join_paths(entries).unwrap_or_else(|_| std::env::var_os("PATH").unwrap_or_default())
}

#[cfg(target_os = "macos")]
fn macos_login_home_dir() -> Option<PathBuf> {
    let mut password_record = MaybeUninit::<libc::passwd>::uninit();
    let mut result = ptr::null_mut();
    let mut buffer = vec![0_u8; 16 * 1024];
    // SAFETY: `getpwuid_r` initializes `password_record` and points `pw_dir` into
    // `buffer` when it returns success. We copy those bytes before the buffer drops.
    let status = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            password_record.as_mut_ptr(),
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut result,
        )
    };
    if status != 0 || result.is_null() {
        return None;
    }
    // SAFETY: A successful `getpwuid_r` call initialized the record and a
    // non-null `pw_dir` is a NUL-terminated C string backed by `buffer`.
    let home = unsafe {
        let password_record = password_record.assume_init();
        if password_record.pw_dir.is_null() {
            return None;
        }
        CStr::from_ptr(password_record.pw_dir).to_bytes()
    };
    if home.is_empty() {
        return None;
    }
    Some(PathBuf::from(OsStr::from_bytes(home)))
}

#[cfg(target_os = "macos")]
fn macos_codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| macos_login_home_dir().map(|home| home.join(".codex")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{QuotaWindow, WindowKind};

    fn tray_quota(kind: WindowKind, remaining: i32, is_unlimited: bool) -> QuotaWindow {
        QuotaWindow {
            kind,
            label: kind.label().into(),
            used_percent: 100 - remaining,
            remaining_percent: remaining,
            window_duration_mins: match kind {
                WindowKind::FiveHour => 300,
                WindowKind::Weekly => 10_080,
            },
            resets_at: None,
            light: LightLevel::Green,
            is_unlimited,
        }
    }

    fn tray_dashboard(five_remaining: i32, weekly_remaining: i32) -> DashboardState {
        DashboardState {
            connection: ConnectionStatus::Online,
            light: LightLevel::Green,
            five_hour: Some(tray_quota(WindowKind::FiveHour, five_remaining, false)),
            weekly: Some(tray_quota(WindowKind::Weekly, weekly_remaining, false)),
            updated_at: Some(1_700_000_000),
            error: None,
            codex_path: None,
        }
    }

    #[test]
    fn configured_codex_path_must_exist() {
        let result = resolve_codex_path(Some("/definitely/not/a/codex/binary"));
        assert!(result.unwrap_err().contains("不存在"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_candidates_include_official_standalone_install_path() {
        let candidates = macos_codex_candidates(Some(Path::new("/Users/Tester")));
        assert_eq!(
            candidates.first().map(PathBuf::as_path),
            Some(Path::new("/Users/Tester/.local/bin/codex"))
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_login_home_is_not_empty() {
        let home = macos_login_home_dir().expect("macOS login user should have a home directory");
        assert!(home.is_absolute());
        assert_ne!(home, Path::new("/"));
    }

    #[test]
    fn windows_candidates_skip_the_posix_npm_shim() {
        assert_eq!(
            codex_candidate_names(true),
            &["codex.exe", "codex.cmd", "codex.bat"]
        );
        assert!(!codex_candidate_names(true).contains(&"codex"));
    }

    #[test]
    fn extensionless_windows_setting_resolves_to_native_launchers() {
        let path = Path::new(r"C:\Users\Tester\AppData\Roaming\npm\codex");
        assert_eq!(
            configured_codex_candidates(path, true),
            vec![
                path.with_extension("exe"),
                path.with_extension("cmd"),
                path.with_extension("bat")
            ]
        );
    }

    #[test]
    fn windows_command_script_is_wrapped_for_cmd_exe() {
        let path = Path::new(r"C:\Users\Jane Doe\AppData\Roaming\npm\codex.cmd");
        assert!(is_windows_command_script(path));
        assert_eq!(
            windows_cmd_app_server_line(path).to_string_lossy(),
            r#"""C:\Users\Jane Doe\AppData\Roaming\npm\codex.cmd" app-server --listen stdio://""#
        );
    }

    #[test]
    fn codex_child_path_places_launcher_directory_first() {
        let path = codex_child_path(Path::new("/opt/homebrew/bin/codex"));
        let entries: Vec<_> = std::env::split_paths(&path).collect();
        assert_eq!(
            entries.first().map(PathBuf::as_path),
            Some(Path::new("/opt/homebrew/bin"))
        );
        assert!(entries.iter().any(|entry| entry == Path::new("/usr/bin")));
    }

    #[test]
    fn generated_icons_have_expected_rgba_size() {
        for level in [
            LightLevel::Gray,
            LightLevel::Green,
            LightLevel::Yellow,
            LightLevel::Red,
        ] {
            let icon = make_tray_icon(level);
            assert_eq!(icon.width(), 36);
            assert_eq!(icon.height(), 36);
            assert_eq!(icon.rgba().len(), 36 * 36 * 4);
        }
    }

    #[test]
    fn windows_tray_uses_the_lower_remaining_quota() {
        let state = tray_dashboard(82, 37);
        assert_eq!(tray_icon_metric(&state), TrayIconMetric::Percent(37));
        assert_eq!(tray_status_title(&state, Locale::ZhCn), "5h 82% · 周 37%");
    }

    #[test]
    fn unlimited_window_does_not_hide_the_limited_quota() {
        let mut state = tray_dashboard(100, 64);
        state.five_hour.as_mut().unwrap().is_unlimited = true;
        assert_eq!(tray_icon_metric(&state), TrayIconMetric::Percent(64));
        assert_eq!(
            tray_status_title(&state, Locale::En),
            "5h Unlimited · W 64%"
        );
    }

    #[test]
    fn windows_numeric_icon_contains_readable_foreground_pixels() {
        let icon = make_windows_tray_icon(LightLevel::Green, TrayIconMetric::Percent(37));
        let foreground_pixels = icon
            .rgba()
            .chunks_exact(4)
            .filter(|pixel| *pixel == [255, 255, 255, 255])
            .count();
        assert!(foreground_pixels > 40);
        assert_ne!(icon.rgba(), make_tray_icon(LightLevel::Green).rgba());

        for metric in [
            TrayIconMetric::Percent(0),
            TrayIconMetric::Percent(100),
            TrayIconMetric::Unlimited,
            TrayIconMetric::Unavailable,
        ] {
            assert_eq!(
                make_windows_tray_icon(LightLevel::Yellow, metric)
                    .rgba()
                    .len(),
                36 * 36 * 4
            );
        }
    }

    #[test]
    fn account_update_signal_survives_until_consumed() {
        let mut signals = ServerSignals::default();
        signals.observe(&json!({
            "method": "account/updated",
            "params": { "authMode": null }
        }));
        signals.observe(&json!({ "id": 7, "result": {} }));
        assert!(signals.take_reconnect_requested());
        assert!(!signals.take_reconnect_requested());
    }

    #[test]
    fn yellow_alert_payload_names_the_affected_window() {
        let payload = localized_alert_notification_payload(
            &[AlertEvent {
                kind: WindowKind::FiveHour,
                level: LightLevel::Yellow,
                remaining_percent: 25,
                resets_at: Some(1_700_000_000),
            }],
            Locale::ZhCn,
        );

        assert_eq!(payload.title, "Codex 余量偏低");
        assert_eq!(payload.body, "5 小时剩余 25%");
    }

    #[test]
    fn any_red_alert_uses_urgent_title_and_combines_windows() {
        let payload = localized_alert_notification_payload(
            &[
                AlertEvent {
                    kind: WindowKind::FiveHour,
                    level: LightLevel::Yellow,
                    remaining_percent: 18,
                    resets_at: None,
                },
                AlertEvent {
                    kind: WindowKind::Weekly,
                    level: LightLevel::Red,
                    remaining_percent: 7,
                    resets_at: None,
                },
            ],
            Locale::ZhCn,
        );

        assert_eq!(payload.title, "Codex 余量即将耗尽");
        assert_eq!(payload.body, "5 小时剩余 18%，一周剩余 7%");
    }

    #[test]
    fn english_alert_payload_is_localized() {
        let payload = localized_alert_notification_payload(
            &[AlertEvent {
                kind: WindowKind::Weekly,
                level: LightLevel::Red,
                remaining_percent: 7,
                resets_at: None,
            }],
            Locale::En,
        );

        assert_eq!(payload.title, "Codex quota is nearly exhausted");
        assert_eq!(payload.body, "Weekly remaining 7%");
    }
}
