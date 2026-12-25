pub mod alerts;
pub mod analytics;
pub mod anjuke;
pub(crate) mod app_ops;
pub mod beike;
pub mod cities;
pub mod config;
pub mod db;
pub mod fang;
pub mod fc917;
pub mod five_i_five_j;
pub mod geo;
pub mod http_client;
pub mod http_server;
pub(crate) mod lianjia;
pub mod models;
pub(crate) mod parse_util;
pub mod presets;
pub mod scheduler;
pub mod service;
pub mod shortcuts;
pub mod sources;
pub mod update;
pub mod xingfuli;

use crate::app_ops::{AppRuntime, ExportPayload, OpError};
use crate::cities::list_cities;
use crate::config::AppPaths;
use crate::scheduler::manage_schedule_action;
use crate::shortcuts::{get_desktop_status, manage_desktop_shortcut_action};
use serde_json::{json, Map, Value};
use std::sync::atomic::Ordering;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, State, Theme, WindowEvent};

const TRAY_ID: &str = "main-tray";

fn sync_tray_visibility(app: &tauri::AppHandle, close_to_tray: bool) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    if close_to_tray {
        let _ = tray.set_visible(true);
        return;
    }
    let main_visible = app
        .get_webview_window("main")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(true);
    if main_visible {
        let _ = tray.set_visible(false);
    }
}

fn show_main_window(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.set_skip_taskbar(false);
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
    if let Some(rt) = app.try_state::<AppRuntime>() {
        sync_tray_visibility(app, rt.close_to_tray.load(Ordering::Relaxed));
    }
}

fn hide_main_window_to_tray(app: &tauri::AppHandle) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_visible(true);
    }
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.set_skip_taskbar(true);
        let _ = win.hide();
    }
}

async fn run_blocking<F>(f: F) -> Result<Value, String>
where
    F: FnOnce() -> Result<Value, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn get_overview(state: State<'_, AppRuntime>, days: Option<i64>) -> Result<Value, String> {
    let rt = state.inner().clone();
    let d = days.unwrap_or(30);
    run_blocking(move || rt.overview_payload(d)).await
}

#[tauri::command]
async fn cmd_list_cities(q: Option<String>, limit: Option<usize>) -> Result<Value, String> {
    let query = q.unwrap_or_default();
    let lim = limit.unwrap_or(40);
    Ok(json!({ "cities": list_cities(&query, lim) }))
}

#[tauri::command]
async fn search_communities(
    state: State<'_, AppRuntime>,
    city: String,
    keyword: String,
    source: Option<String>,
) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || {
        rt.service
            .search_communities(&city, &keyword, source.as_deref())
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
async fn discover_district_hot(
    state: State<'_, AppRuntime>,
    city: String,
    district: String,
    limit: Option<usize>,
) -> Result<Value, String> {
    let rt = state.inner().clone();
    let lim = limit.unwrap_or(20);
    run_blocking(move || {
        rt.service
            .discover_district_communities(&city, &district, lim)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
async fn batch_add_communities(
    state: State<'_, AppRuntime>,
    payload: Value,
) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || rt.batch_add_and_sync(&payload, "desktop_batch")).await
}

#[tauri::command]
async fn get_community_history(
    state: State<'_, AppRuntime>,
    community_id: i64,
    days: Option<i64>,
) -> Result<Value, String> {
    let rt = state.inner().clone();
    let d = days.unwrap_or(90);
    run_blocking(move || {
        rt.community_history_payload(community_id, d)
            .map_err(OpError::into_message)
    })
    .await
}

#[tauri::command]
async fn get_community_listings(
    state: State<'_, AppRuntime>,
    community_id: i64,
    date: Option<String>,
    listing_type: Option<String>,
    include_excluded: Option<bool>,
) -> Result<Value, String> {
    let rt = state.inner().clone();
    let inc = include_excluded.unwrap_or(false);
    run_blocking(move || {
        rt.community_listings_payload(community_id, date.as_deref(), listing_type.as_deref(), inc)
    })
    .await
}

#[tauri::command]
async fn add_community(state: State<'_, AppRuntime>, payload: Value) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || rt.add_community_and_sync(&payload, "desktop_add")).await
}

#[tauri::command]
async fn update_community(
    state: State<'_, AppRuntime>,
    community_id: i64,
    fields: Map<String, Value>,
) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || {
        rt.service
            .update_community_and_recalc(community_id, &Value::Object(fields))
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
async fn delete_community(state: State<'_, AppRuntime>, community_id: i64) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || {
        rt.delete_community_payload(community_id)
            .map_err(OpError::into_message)
    })
    .await
}

#[tauri::command]
async fn start_sync(
    state: State<'_, AppRuntime>,
    community_id: Option<i64>,
    district: Option<String>,
    community_ids: Option<Vec<i64>>,
    force: Option<bool>,
) -> Result<Value, String> {
    let started = state.coordinator.start_async_filtered(
        community_id,
        district,
        community_ids,
        force.unwrap_or(true),
        "desktop",
    );
    Ok(json!({ "started": started, "sync_state": state.coordinator.status() }))
}

#[tauri::command]
async fn get_sync_status(state: State<'_, AppRuntime>) -> Result<Value, String> {
    Ok(json!(state.coordinator.status()))
}

#[tauri::command]
async fn get_source_config(state: State<'_, AppRuntime>) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || Ok(rt.service.get_source_config_status())).await
}

#[tauri::command]
async fn update_source_config(
    state: State<'_, AppRuntime>,
    payload: Value,
) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || {
        rt.service
            .update_source_config(&payload)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
async fn update_source_cookies(
    state: State<'_, AppRuntime>,
    payload: Value,
) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || {
        rt.service
            .update_source_cookie(&payload)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
async fn test_source_cookie(
    state: State<'_, AppRuntime>,
    source_id: String,
    city: Option<String>,
    keyword: Option<String>,
) -> Result<Value, String> {
    let rt = state.inner().clone();
    let c = city.unwrap_or_else(|| "福州".to_string());
    let kw = keyword.unwrap_or_default();
    run_blocking(move || {
        rt.service
            .test_source_cookie(&source_id, &c, &kw)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
async fn verify_beike_access(
    state: State<'_, AppRuntime>,
    target: String,
    city: Option<String>,
    keyword: Option<String>,
) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || {
        Ok(rt.verify_beike_access_payload(
            &target,
            city.as_deref().unwrap_or(""),
            keyword.as_deref().unwrap_or(""),
        ))
    })
    .await
}

#[tauri::command]
async fn probe_sources(
    state: State<'_, AppRuntime>,
    city: String,
    keyword: String,
) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || {
        rt.service
            .probe_sources(&city, &keyword)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
async fn sync_market_history(
    state: State<'_, AppRuntime>,
    force: Option<bool>,
) -> Result<Value, String> {
    let rt = state.inner().clone();
    let f = force.unwrap_or(true);
    run_blocking(move || {
        rt.service
            .sync_market_price_history(f)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
async fn get_schedule_status(state: State<'_, AppRuntime>) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || Ok(rt.schedule_status_payload())).await
}

#[tauri::command]
async fn manage_schedule(state: State<'_, AppRuntime>, payload: Value) -> Result<Value, String> {
    let paths = state.paths.clone();
    run_blocking(move || manage_schedule_action(&paths, &payload)).await
}

#[tauri::command]
async fn cmd_get_desktop_status(state: State<'_, AppRuntime>) -> Result<Value, String> {
    let paths = state.paths.clone();
    run_blocking(move || Ok(get_desktop_status(&paths))).await
}

#[tauri::command]
async fn manage_desktop_shortcut(
    state: State<'_, AppRuntime>,
    payload: Value,
) -> Result<Value, String> {
    let paths = state.paths.clone();
    run_blocking(move || manage_desktop_shortcut_action(&paths, &payload)).await
}

#[tauri::command]
fn get_desktop_behavior(state: State<'_, AppRuntime>) -> Result<Value, String> {
    Ok(state.desktop_behavior_payload())
}

#[tauri::command]
async fn update_desktop_behavior(
    app: tauri::AppHandle,
    state: State<'_, AppRuntime>,
    payload: Value,
) -> Result<Value, String> {
    let rt = state.inner().clone();
    let res = run_blocking(move || rt.update_desktop_behavior_payload(&payload)).await?;
    let enabled = res
        .get("close_to_tray")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    sync_tray_visibility(&app, enabled);
    Ok(res)
}

#[tauri::command]
fn window_hide_to_tray(app: tauri::AppHandle) -> Result<(), String> {
    hide_main_window_to_tray(&app);
    Ok(())
}

#[tauri::command]
async fn export_data(
    state: State<'_, AppRuntime>,
    format: Option<String>,
    community_id: Option<i64>,
    days: Option<i64>,
) -> Result<Value, String> {
    let rt = state.inner().clone();
    let fmt = format.unwrap_or_else(|| "csv".to_string());
    let d = days.unwrap_or(365);
    run_blocking(move || {
        rt.export_payload(&fmt, community_id, d)
            .map(ExportPayload::into_json)
    })
    .await
}

#[tauri::command]
fn set_window_theme(window: tauri::WebviewWindow, theme: String) -> Result<(), String> {
    let target = if theme == "dark" {
        Some(Theme::Dark)
    } else {
        Some(Theme::Light)
    };
    window.set_theme(target).map_err(|e| e.to_string())
}

#[tauri::command]
fn window_minimize(window: tauri::WebviewWindow) -> Result<(), String> {
    window.minimize().map_err(|e| e.to_string())
}

#[tauri::command]
fn window_toggle_maximize(window: tauri::WebviewWindow) -> Result<bool, String> {
    let is_max = window.is_maximized().map_err(|e| e.to_string())?;
    if is_max {
        window.unmaximize().map_err(|e| e.to_string())?;
        Ok(false)
    } else {
        window.maximize().map_err(|e| e.to_string())?;
        Ok(true)
    }
}

#[tauri::command]
fn window_close(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppRuntime>,
) -> Result<(), String> {
    if state.close_to_tray.load(Ordering::Relaxed) && !state.allow_exit.load(Ordering::SeqCst) {
        hide_main_window_to_tray(&app);
        return Ok(());
    }
    window.close().map_err(|e| e.to_string())
}

#[tauri::command]
fn window_start_dragging(window: tauri::WebviewWindow) -> Result<(), String> {
    window.start_dragging().map_err(|e| e.to_string())
}

#[tauri::command]
fn window_get_state(window: tauri::WebviewWindow) -> Result<Value, String> {
    let maximized = window.is_maximized().unwrap_or(false);
    let always_on_top = window.is_always_on_top().unwrap_or(false);
    Ok(json!({
        "maximized": maximized,
        "always_on_top": always_on_top
    }))
}

#[tauri::command]
fn window_toggle_pin(window: tauri::WebviewWindow) -> Result<bool, String> {
    let next = !window.is_always_on_top().unwrap_or(false);
    window.set_always_on_top(next).map_err(|e| e.to_string())?;
    Ok(next)
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    crate::shortcuts::open_external_url(&url)
}

#[tauri::command]
async fn get_market_insights(state: State<'_, AppRuntime>) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || rt.market_insights_payload()).await
}

#[tauri::command]
async fn get_community_insights(
    state: State<'_, AppRuntime>,
    community_id: i64,
) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || {
        rt.community_insights_payload(community_id)
            .map_err(OpError::into_message)
    })
    .await
}

#[tauri::command]
async fn get_alert_config(state: State<'_, AppRuntime>) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || Ok(rt.alert_config_payload())).await
}

#[tauri::command]
async fn update_alert_config(state: State<'_, AppRuntime>, payload: Value) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || rt.update_alert_config_payload(&payload)).await
}

#[tauri::command]
async fn test_alert_delivery(state: State<'_, AppRuntime>) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || rt.test_alert_delivery_payload()).await
}

#[tauri::command]
async fn get_city_map_boundary(
    state: State<'_, AppRuntime>,
    city: String,
) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || rt.city_map_boundary_payload(&city)).await
}

#[tauri::command]
async fn geocode_community(
    state: State<'_, AppRuntime>,
    community_id: i64,
    force: Option<bool>,
) -> Result<Value, String> {
    let rt = state.inner().clone();
    let f = force.unwrap_or(false);
    run_blocking(move || {
        rt.geocode_community_payload(community_id, f)
            .map_err(OpError::into_message)
    })
    .await
}

#[tauri::command]
async fn start_geocode_batch(
    state: State<'_, AppRuntime>,
    city: Option<String>,
    force: Option<bool>,
) -> Result<Value, String> {
    Ok(state.start_geocode_batch_payload(city, force.unwrap_or(false)))
}

#[tauri::command]
async fn get_geocode_status(state: State<'_, AppRuntime>) -> Result<Value, String> {
    Ok(json!(state.geocoder.status()))
}

#[tauri::command]
async fn get_map_tile(
    state: State<'_, AppRuntime>,
    layer: String,
    z: u8,
    x: u32,
    y: u32,
) -> Result<tauri::ipc::Response, String> {
    let rt = state.inner().clone();
    let tile = tauri::async_runtime::spawn_blocking(move || rt.map_tile_payload(&layer, z, x, y))
        .await
        .map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(tile.bytes))
}

#[tauri::command]
async fn get_map_tile_cache_stats(state: State<'_, AppRuntime>) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || Ok(rt.map_tile_cache_stats_payload())).await
}

#[tauri::command]
async fn clear_map_tile_cache(state: State<'_, AppRuntime>) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || rt.clear_map_tile_cache_payload()).await
}

#[tauri::command]
async fn get_app_update_status(state: State<'_, AppRuntime>) -> Result<Value, String> {
    Ok(json!(state.updater.status()))
}

#[tauri::command]
async fn check_app_update(state: State<'_, AppRuntime>) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || rt.updater.check().map(|st| json!(st)).map_err(|e| e.to_string())).await
}

#[tauri::command]
async fn download_app_update(state: State<'_, AppRuntime>) -> Result<Value, String> {
    let rt = state.inner().clone();
    run_blocking(move || {
        rt.updater
            .download()
            .map(|st| json!(st))
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
async fn install_app_update(
    app: tauri::AppHandle,
    state: State<'_, AppRuntime>,
) -> Result<Value, String> {
    let rt = state.inner().clone();
    let allow_exit = rt.allow_exit.clone();
    run_blocking(move || {
        rt.install_update_and_schedule_exit(move || {
            allow_exit.store(true, Ordering::SeqCst);
            app.exit(0);
        })
    })
    .await
}

pub fn run_desktop_app(paths: AppPaths) {
    let runtime = AppRuntime::bootstrap(
        paths,
        "Desktop mode started (Tauri v2 frameless WebView2)",
    )
    .expect("failed to initialize HomeViewerService");
    let initial_close_to_tray = runtime.close_to_tray.load(Ordering::Relaxed);

    tauri::Builder::default()
        .manage(runtime)
        .setup(move |app| {
            let show_item = MenuItem::with_id(app, "tray_show", "显示主窗口", true, None::<&str>)?;
            let hide_item =
                MenuItem::with_id(app, "tray_hide", "隐藏到系统托盘", true, None::<&str>)?;
            let sync_item =
                MenuItem::with_id(app, "tray_sync", "立即采集今日数据", true, None::<&str>)?;
            let sep = PredefinedMenuItem::separator(app)?;
            let quit_item = MenuItem::with_id(app, "tray_quit", "完全退出", true, None::<&str>)?;
            let menu = Menu::with_items(
                app,
                &[&show_item, &hide_item, &sync_item, &sep, &quit_item],
            )?;

            let mut tray_builder = TrayIconBuilder::with_id(TRAY_ID)
                .tooltip("小区租售比日度监测台（点击显示主窗口）")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "tray_show" => show_main_window(app),
                    "tray_hide" => hide_main_window_to_tray(app),
                    "tray_sync" => {
                        if let Some(rt) = app.try_state::<AppRuntime>() {
                            let _ = rt.coordinator.start_async(None, true, "tray");
                        }
                    }
                    "tray_quit" => {
                        if let Some(rt) = app.try_state::<AppRuntime>() {
                            rt.allow_exit.store(true, Ordering::SeqCst);
                        }
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| match event {
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    }
                    | TrayIconEvent::DoubleClick {
                        button: MouseButton::Left,
                        ..
                    } => {
                        show_main_window(tray.app_handle());
                    }
                    _ => {}
                });
            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _tray = tray_builder.build(app)?;
            sync_tray_visibility(app.handle(), initial_close_to_tray);

            if let Some(win) = app.get_webview_window("main") {
                let _ = win.set_focus();
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let rt = window.state::<AppRuntime>();
                if rt.close_to_tray.load(Ordering::Relaxed) && !rt.allow_exit.load(Ordering::SeqCst)
                {
                    api.prevent_close();
                    hide_main_window_to_tray(window.app_handle());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_overview,
            cmd_list_cities,
            search_communities,
            discover_district_hot,
            batch_add_communities,
            get_community_history,
            get_community_listings,
            get_market_insights,
            get_community_insights,
            get_alert_config,
            update_alert_config,
            test_alert_delivery,
            get_city_map_boundary,
            geocode_community,
            start_geocode_batch,
            get_geocode_status,
            get_map_tile,
            get_map_tile_cache_stats,
            clear_map_tile_cache,
            add_community,
            update_community,
            delete_community,
            start_sync,
            get_sync_status,
            get_source_config,
            update_source_config,
            update_source_cookies,
            test_source_cookie,
            verify_beike_access,
            probe_sources,
            sync_market_history,
            get_schedule_status,
            manage_schedule,
            cmd_get_desktop_status,
            manage_desktop_shortcut,
            get_desktop_behavior,
            update_desktop_behavior,
            get_app_update_status,
            check_app_update,
            download_app_update,
            install_app_update,
            export_data,
            set_window_theme,
            window_minimize,
            window_toggle_maximize,
            window_close,
            window_hide_to_tray,
            window_start_dragging,
            window_get_state,
            window_toggle_pin,
            open_external_url,
        ])
        .run(tauri::generate_context!())
        .expect("error while running HomeViewer Tauri application");
}
