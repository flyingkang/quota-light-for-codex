mod app_state;
mod domain;
mod i18n;
mod monitor;
mod notifications;
mod persistence;
mod protocol;

use app_state::AppRuntime;
use domain::{DashboardState, LightLevel, Settings};
use i18n::Locale;
use monitor::{make_tray_icon, spawn_monitor, TrayStatusMenuItem};
use notifications::PermissionState;
use persistence::{load_alert_memory, load_settings, save_settings};
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, State,
};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt as _};

#[cfg(target_os = "macos")]
const SHOW_MAIN_WINDOW_MENU_ID: &str = "show_main_window";

#[tauri::command]
async fn get_dashboard_state(state: State<'_, AppRuntime>) -> Result<DashboardState, String> {
    Ok(state.dashboard.read().await.clone())
}

#[tauri::command]
async fn get_settings(state: State<'_, AppRuntime>) -> Result<Settings, String> {
    Ok(state.settings.read().await.clone())
}

#[tauri::command]
async fn refresh_now(state: State<'_, AppRuntime>) -> Result<(), String> {
    state.request_refresh()
}

#[tauri::command]
async fn save_settings_command(
    app: AppHandle,
    state: State<'_, AppRuntime>,
    settings: Settings,
) -> Result<Settings, String> {
    let mut settings = settings.normalized()?;
    let previous_settings = state.settings.read().await.clone();
    if settings.notifications_enabled {
        let permission = notifications::ensure_permission().await?;
        if permission != PermissionState::Granted {
            settings.notifications_enabled = false;
        }
    }
    apply_autostart(&app, settings.launch_at_login)?;
    save_settings(&app, &settings)?;
    *state.settings.write().await = settings.clone();
    if previous_settings.codex_path != settings.codex_path {
        state.request_reconnect().await?;
    } else {
        state.request_refresh()?;
    }
    Ok(settings)
}

#[tauri::command]
async fn notification_permission() -> Result<String, String> {
    Ok(notifications::permission_state().await?.label().to_string())
}

#[tauri::command]
async fn test_notification(
    app: AppHandle,
    state: State<'_, AppRuntime>,
) -> Result<Settings, String> {
    let locale = Locale::from_env();
    let payload = notifications::NotificationPayload::new(
        locale.test_notification_title(),
        locale.test_notification_body(),
    );
    notifications::send_after_permission(&payload).await?;
    let mut settings = state.settings.read().await.clone();
    settings.notifications_enabled = true;
    save_settings(&app, &settings)?;
    *state.settings.write().await = settings.clone();
    let _ = state.request_refresh();
    Ok(settings)
}

fn apply_autostart(app: &AppHandle, enabled: bool) -> Result<(), String> {
    if cfg!(debug_assertions) {
        return Ok(());
    }
    let manager = app.autolaunch();
    if enabled {
        manager.enable().map_err(|error| error.to_string())
    } else {
        manager.disable().map_err(|error| error.to_string())
    }
}

#[cfg(target_os = "macos")]
fn install_main_window_menu(
    app: &mut tauri::App,
    locale: Locale,
) -> Result<(), Box<dyn std::error::Error>> {
    let show_main_item = MenuItem::with_id(
        app,
        SHOW_MAIN_WINDOW_MENU_ID,
        locale.show_main_window(),
        true,
        None::<&str>,
    )?;
    let app_menu = app
        .menu()
        .ok_or_else(|| std::io::Error::other("macOS application menu is unavailable"))?;
    let window_item = app_menu
        .get(tauri::menu::WINDOW_SUBMENU_ID)
        .ok_or_else(|| std::io::Error::other("macOS Window menu is unavailable"))?;
    let window_menu = window_item
        .as_submenu()
        .ok_or_else(|| std::io::Error::other("macOS Window menu has an unexpected type"))?;
    window_menu.append(&PredefinedMenuItem::separator(app)?)?;
    window_menu.append(&show_main_item)?;

    app.on_menu_event(|app, event| {
        if event.id().as_ref() == SHOW_MAIN_WINDOW_MENU_ID {
            show_main_window(app);
        }
    });
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    notifications::initialize();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--background"]),
        ))
        .plugin(tauri_plugin_store::Builder::new().build())
        .setup(|app| {
            #[cfg(target_os = "macos")]
            app.handle()
                .set_activation_policy(if is_background_launch() {
                    tauri::ActivationPolicy::Accessory
                } else {
                    tauri::ActivationPolicy::Regular
                })?;

            let mut settings = load_settings(app.handle());
            if !cfg!(debug_assertions)
                && apply_autostart(app.handle(), settings.launch_at_login).is_err()
            {
                settings.launch_at_login = false;
                let _ = save_settings(app.handle(), &settings);
            }
            let alert_memory = load_alert_memory(app.handle());
            let (runtime, refresh_rx) = AppRuntime::new(settings.clone());
            app.manage(runtime.clone());

            let locale = Locale::from_env();
            #[cfg(target_os = "macos")]
            install_main_window_menu(app, locale)?;
            let status_item = MenuItem::with_id(app, "status", "Codex —", false, None::<&str>)?;
            let separator = PredefinedMenuItem::separator(app)?;
            let show_item =
                MenuItem::with_id(app, "show", locale.show_details(), true, None::<&str>)?;
            let refresh_item =
                MenuItem::with_id(app, "refresh", locale.refresh_now(), true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", locale.quit(), true, None::<&str>)?;
            let menu = Menu::with_items(
                app,
                &[
                    &status_item,
                    &separator,
                    &show_item,
                    &refresh_item,
                    &quit_item,
                ],
            )?;
            app.manage(TrayStatusMenuItem(status_item));

            TrayIconBuilder::with_id("quota")
                .title("Codex —")
                .tooltip(locale.connecting())
                .icon(make_tray_icon(LightLevel::Gray))
                .icon_as_template(false)
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "show" => show_main_window(app),
                    "refresh" => {
                        let _ = app.state::<AppRuntime>().request_refresh();
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if matches!(
                        event,
                        TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        }
                    ) {
                        show_main_window(tray.app_handle());
                    }
                })
                .build(app)?;

            if is_background_launch() {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.hide();
                }
            } else {
                show_main_window(app.handle());
            }
            spawn_monitor(app.handle().clone(), runtime, refresh_rx, alert_memory);
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_dashboard_state,
            get_settings,
            refresh_now,
            save_settings_command,
            notification_permission,
            test_notification
        ])
        .build(tauri::generate_context!())
        .expect("error while building Quota Light for Codex");

    app.run(|_app, _event| {
        #[cfg(target_os = "macos")]
        if matches!(_event, tauri::RunEvent::Reopen { .. }) {
            show_main_window(_app);
        }
    });
}

fn show_main_window(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);

    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn is_background_launch() -> bool {
    std::env::args_os().any(|argument| argument == "--background")
}
