pub mod analytics;
pub mod anjuke;
pub mod beike;
pub mod cities;
pub mod config;
pub mod db;
pub mod fang;
pub mod fc917;
pub mod five_i_five_j;
pub mod http_client;
pub mod http_server;
pub mod lianjia;
pub mod models;
pub mod presets;
pub mod scheduler;
pub mod service;
pub mod shortcuts;
pub mod sources;
pub mod update;
pub mod wuba;
pub mod xingfuli;

use crate::cities::list_cities;
use crate::config::AppPaths;
use crate::scheduler::{
    get_windows_task_status, install_windows_task, read_recent_logs, trigger_windows_task_now,
    uninstall_windows_task,
};
use crate::service::{AddCommunityInput, BatchAddItem, HomeViewerService, SyncCoordinator};
use crate::shortcuts::{
    get_desktop_status, install_desktop_shortcuts, uninstall_desktop_shortcuts,
};
use crate::update::UpdateManager;
use serde_json::{json, Map, Value};
use std::sync::Arc;
use tauri::{Manager, State, Theme};

pub struct AppState {
    pub service: Arc<HomeViewerService>,
    pub coordinator: Arc<SyncCoordinator>,
    pub updater: Arc<UpdateManager>,
    pub paths: AppPaths,
}

fn parse_opt_f64(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn parse_str_vec(v: Option<&Value>) -> Option<Vec<String>> {
    let arr = v?.as_array()?;
    Some(
        arr.iter()
            .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect(),
    )
}

fn parse_int_vec(v: Option<&Value>) -> Option<Vec<i32>> {
    let arr = v?.as_array()?;
    Some(
        arr.iter()
            .filter_map(|x| {
                x.as_i64()
                    .map(|n| n as i32)
                    .or_else(|| x.as_str().and_then(|s| s.trim().parse::<i32>().ok()))
            })
            .collect(),
    )
}

#[tauri::command]
async fn get_overview(state: State<'_, AppState>, days: Option<i64>) -> Result<Value, String> {
    let svc = Arc::clone(&state.service);
    let coord = Arc::clone(&state.coordinator);
    let paths = state.paths.clone();
    let d = days.unwrap_or(30);
    tauri::async_runtime::spawn_blocking(move || {
        let mut data = svc.get_overview(d).map_err(|e| e.to_string())?;
        if let Some(obj) = data.as_object_mut() {
            obj.insert("sync_state".into(), json!(coord.status()));
            obj.insert("schedule".into(), get_windows_task_status(&paths));
        }
        Ok(data)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn cmd_list_cities(q: Option<String>, limit: Option<usize>) -> Result<Value, String> {
    let query = q.unwrap_or_default();
    let lim = limit.unwrap_or(40);
    Ok(json!({ "cities": list_cities(&query, lim) }))
}

#[tauri::command]
async fn search_communities(
    state: State<'_, AppState>,
    city: String,
    keyword: String,
    source: Option<String>,
) -> Result<Value, String> {
    let svc = Arc::clone(&state.service);
    tauri::async_runtime::spawn_blocking(move || {
        svc.search_communities(&city, &keyword, source.as_deref())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn discover_district_hot(
    state: State<'_, AppState>,
    city: String,
    district: String,
    limit: Option<usize>,
) -> Result<Value, String> {
    let svc = Arc::clone(&state.service);
    let lim = limit.unwrap_or(20);
    tauri::async_runtime::spawn_blocking(move || {
        svc.discover_district_communities(&city, &district, lim)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn batch_add_communities(
    state: State<'_, AppState>,
    payload: Value,
) -> Result<Value, String> {
    let svc = Arc::clone(&state.service);
    let coord = Arc::clone(&state.coordinator);
    tauri::async_runtime::spawn_blocking(move || {
        let city = payload
            .get("city")
            .and_then(|v| v.as_str())
            .unwrap_or("福州")
            .to_string();
        let default_district = payload
            .get("district")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let default_segment = payload
            .get("property_segment")
            .and_then(|v| v.as_str())
            .unwrap_or("all")
            .to_string();
        let want_sync = payload
            .get("sync_now")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let raw_items = payload
            .get("items")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut items: Vec<BatchAddItem> = Vec::new();
        for it in raw_items {
            if let Ok(parsed) = serde_json::from_value::<BatchAddItem>(it.clone()) {
                items.push(parsed);
            } else if let Some(s) = it.as_str() {
                items.push(BatchAddItem {
                    display_name: s.to_string(),
                    district: String::new(),
                    search_keyword: String::new(),
                    fang_newcode: String::new(),
                    property_segment: String::new(),
                    notes: String::new(),
                });
            }
        }
        let mut res = svc
            .batch_add_communities(&city, &default_district, items, &default_segment)
            .map_err(|e| e.to_string())?;
        if want_sync {
            let added_ids: Vec<i64> = res
                .get("added_ids")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|x| x.as_i64()).collect())
                .unwrap_or_default();
            if !added_ids.is_empty() {
                let started =
                    coord.start_async_filtered(None, None, Some(added_ids), false, "desktop_batch");
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("sync_started".into(), json!(started));
                    obj.insert("sync_state".into(), json!(coord.status()));
                }
            }
        }
        Ok(res)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn get_community_history(
    state: State<'_, AppState>,
    community_id: i64,
    days: Option<i64>,
) -> Result<Value, String> {
    let svc = Arc::clone(&state.service);
    let d = days.unwrap_or(90);
    tauri::async_runtime::spawn_blocking(move || {
        let Some(comm) = svc.db.get_community(community_id).map_err(|e| e.to_string())? else {
            return Err("小区不存在".to_string());
        };
        let history = svc
            .db
            .get_snapshots_history(community_id, d)
            .map_err(|e| e.to_string())?;
        Ok(json!({ "community": comm, "history": history }))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn get_community_listings(
    state: State<'_, AppState>,
    community_id: i64,
    date: Option<String>,
    listing_type: Option<String>,
    include_excluded: Option<bool>,
) -> Result<Value, String> {
    let svc = Arc::clone(&state.service);
    let inc = include_excluded.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || {
        let rows = svc
            .db
            .get_listings_for_snapshot(
                community_id,
                date.as_deref(),
                listing_type.as_deref(),
                inc,
            )
            .map_err(|e| e.to_string())?;
        Ok(json!({
            "community_id": community_id,
            "count": rows.len(),
            "listings": rows,
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn add_community(state: State<'_, AppState>, payload: Value) -> Result<Value, String> {
    let svc = Arc::clone(&state.service);
    let coord = Arc::clone(&state.coordinator);
    tauri::async_runtime::spawn_blocking(move || {
        let input = AddCommunityInput {
            city: payload.get("city").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            display_name: payload.get("display_name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            district: payload.get("district").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            search_keyword: payload.get("search_keyword").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            fang_newcode: payload.get("fang_newcode").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            source_preference: payload.get("source_preference").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            match_keywords: parse_str_vec(payload.get("match_keywords")),
            exclude_keywords: parse_str_vec(payload.get("exclude_keywords")),
            property_segment: payload.get("property_segment").and_then(|v| v.as_str()).unwrap_or("all").to_string(),
            min_area: parse_opt_f64(payload.get("min_area")),
            max_area: parse_opt_f64(payload.get("max_area")),
            room_counts: parse_int_vec(payload.get("room_counts")),
            title_include_keywords: parse_str_vec(payload.get("title_include_keywords")),
            title_exclude_keywords: parse_str_vec(payload.get("title_exclude_keywords")),
            dedup_similar: payload.get("dedup_similar").and_then(|v| v.as_bool()).unwrap_or(true),
            sale_discount_pct: parse_opt_f64(payload.get("sale_discount_pct")),
            vacancy_months: parse_opt_f64(payload.get("vacancy_months")),
            annual_holding_cost_sqm: parse_opt_f64(payload.get("annual_holding_cost_sqm")),
            tx_cost_pct: parse_opt_f64(payload.get("tx_cost_pct")),
            notes: payload.get("notes").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            auto_discover: payload.get("auto_discover").and_then(|v| v.as_bool()).unwrap_or(true),
            sync_now: false,
        };
        let want_sync = payload.get("sync_now").and_then(|v| v.as_bool()).unwrap_or(true);
        let mut res = svc.add_community(input).map_err(|e| e.to_string())?;
        if want_sync {
            if let Some(cid) = res
                .get("community")
                .and_then(|c| c.get("id"))
                .and_then(|v| v.as_i64())
            {
                let started = coord.start_async(Some(cid), true, "desktop_add");
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("sync_started".into(), json!(started));
                }
            }
        }
        Ok(res)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn update_community(
    state: State<'_, AppState>,
    community_id: i64,
    fields: Map<String, Value>,
) -> Result<Value, String> {
    let svc = Arc::clone(&state.service);
    tauri::async_runtime::spawn_blocking(move || {
        let need_recalc = [
            "sale_discount_pct",
            "vacancy_months",
            "annual_holding_cost_sqm",
            "tx_cost_pct",
        ]
        .iter()
        .any(|k| fields.contains_key(*k));

        let updated = svc
            .db
            .update_community(community_id, &fields)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "小区不存在".to_string())?;
        let recalc = if need_recalc {
            svc.recalculate_net_yield_history(community_id).unwrap_or(0)
        } else {
            0
        };
        Ok(json!({ "community": updated, "recalculated_snapshots": recalc }))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn delete_community(state: State<'_, AppState>, community_id: i64) -> Result<Value, String> {
    let svc = Arc::clone(&state.service);
    tauri::async_runtime::spawn_blocking(move || {
        let deleted = svc
            .db
            .delete_community(community_id)
            .map_err(|e| e.to_string())?;
        if !deleted {
            return Err("小区不存在".to_string());
        }
        Ok(json!({ "deleted": true, "id": community_id }))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn start_sync(
    state: State<'_, AppState>,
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
async fn get_sync_status(state: State<'_, AppState>) -> Result<Value, String> {
    Ok(json!(state.coordinator.status()))
}

#[tauri::command]
async fn get_source_config(state: State<'_, AppState>) -> Result<Value, String> {
    let svc = Arc::clone(&state.service);
    tauri::async_runtime::spawn_blocking(move || Ok(svc.get_source_config_status()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn update_source_config(
    state: State<'_, AppState>,
    payload: Value,
) -> Result<Value, String> {
    let svc = Arc::clone(&state.service);
    tauri::async_runtime::spawn_blocking(move || {
        svc.update_source_config(&payload)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn update_source_cookies(
    state: State<'_, AppState>,
    payload: Value,
) -> Result<Value, String> {
    let svc = Arc::clone(&state.service);
    tauri::async_runtime::spawn_blocking(move || {
        svc.update_source_cookie(&payload)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn test_source_cookie(
    state: State<'_, AppState>,
    source_id: String,
    city: Option<String>,
    keyword: Option<String>,
) -> Result<Value, String> {
    let svc = Arc::clone(&state.service);
    let c = city.unwrap_or_else(|| "福州".to_string());
    let kw = keyword.unwrap_or_else(|| "中海寰宇".to_string());
    tauri::async_runtime::spawn_blocking(move || {
        svc.test_source_cookie(&source_id, &c, &kw)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn probe_sources(
    state: State<'_, AppState>,
    city: String,
    keyword: String,
) -> Result<Value, String> {
    let svc = Arc::clone(&state.service);
    tauri::async_runtime::spawn_blocking(move || {
        svc.probe_sources(&city, &keyword)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn sync_market_history(
    state: State<'_, AppState>,
    force: Option<bool>,
) -> Result<Value, String> {
    let svc = Arc::clone(&state.service);
    let f = force.unwrap_or(true);
    tauri::async_runtime::spawn_blocking(move || {
        svc.sync_market_price_history(f).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn get_schedule_status(state: State<'_, AppState>) -> Result<Value, String> {
    let paths = state.paths.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut st = get_windows_task_status(&paths);
        if let Some(obj) = st.as_object_mut() {
            obj.insert("recent_logs".into(), json!(read_recent_logs(&paths, 60)));
        }
        Ok(st)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn manage_schedule(state: State<'_, AppState>, payload: Value) -> Result<Value, String> {
    let paths = state.paths.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let action = payload.get("action").and_then(|v| v.as_str()).unwrap_or("install");
        let res = match action {
            "install" => install_windows_task(
                &paths,
                payload.get("time").and_then(|v| v.as_str()).unwrap_or("09:30"),
                payload
                    .get("include_logon_catchup")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
            ),
            "uninstall" => uninstall_windows_task(),
            "run-now" => trigger_windows_task_now(),
            other => return Err(format!("不支持的定时任务动作: {other}")),
        };
        Ok(res)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn cmd_get_desktop_status(state: State<'_, AppState>) -> Result<Value, String> {
    let paths = state.paths.clone();
    tauri::async_runtime::spawn_blocking(move || Ok(get_desktop_status(&paths)))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn manage_desktop_shortcut(
    state: State<'_, AppState>,
    payload: Value,
) -> Result<Value, String> {
    let paths = state.paths.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let action = payload.get("action").and_then(|v| v.as_str()).unwrap_or("install");
        let res = match action {
            "install" => install_desktop_shortcuts(
                &paths,
                payload.get("workspace").and_then(|v| v.as_bool()).unwrap_or(true),
                payload.get("start_menu").and_then(|v| v.as_bool()).unwrap_or(false),
                payload.get("desktop").and_then(|v| v.as_bool()).unwrap_or(false),
            ),
            "uninstall" => uninstall_desktop_shortcuts(
                &paths,
                payload.get("workspace").and_then(|v| v.as_bool()).unwrap_or(false),
                payload.get("start_menu").and_then(|v| v.as_bool()).unwrap_or(true),
                payload.get("desktop").and_then(|v| v.as_bool()).unwrap_or(true),
            ),
            other => return Err(format!("不支持的动作: {other}")),
        };
        Ok(res)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn export_data(
    state: State<'_, AppState>,
    format: Option<String>,
    community_id: Option<i64>,
    days: Option<i64>,
) -> Result<Value, String> {
    let svc = Arc::clone(&state.service);
    let fmt = format.unwrap_or_else(|| "csv".to_string());
    let d = days.unwrap_or(365);
    tauri::async_runtime::spawn_blocking(move || {
        let content = svc
            .export_data(&fmt, community_id, d)
            .map_err(|e| e.to_string())?;
        let filename = if fmt.eq_ignore_ascii_case("json") {
            "home_viewer_export.json"
        } else {
            "home_viewer_export.csv"
        };
        Ok(json!({ "filename": filename, "content": content }))
    })
    .await
    .map_err(|e| e.to_string())?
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
fn window_close(window: tauri::WebviewWindow) -> Result<(), String> {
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
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("仅允许打开 HTTP/HTTPS 链接".to_string());
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("cmd")
            .args(["/C", "start", "", &url])
            .creation_flags(0x08000000)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&url)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&url)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
async fn get_app_update_status(state: State<'_, AppState>) -> Result<Value, String> {
    Ok(json!(state.updater.status()))
}

#[tauri::command]
async fn check_app_update(state: State<'_, AppState>) -> Result<Value, String> {
    let updater = Arc::clone(&state.updater);
    tauri::async_runtime::spawn_blocking(move || {
        updater
            .check()
            .map(|st| json!(st))
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn download_app_update(state: State<'_, AppState>) -> Result<Value, String> {
    let updater = Arc::clone(&state.updater);
    tauri::async_runtime::spawn_blocking(move || {
        updater
            .download()
            .map(|st| json!(st))
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn install_app_update(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<Value, String> {
    let updater = Arc::clone(&state.updater);
    let status = tauri::async_runtime::spawn_blocking(move || {
        updater.install().map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;

    let need_exit = status.restart_required;
    let payload = json!(status);
    if need_exit {
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(350));
            app.exit(0);
        });
    }
    Ok(payload)
}

pub fn run_desktop_app(paths: AppPaths) {
    let service = Arc::new(
        HomeViewerService::new(paths.clone()).expect("failed to initialize HomeViewerService"),
    );
    let _ = service.ensure_default_watchlist();
    let comm_count = service.db.list_communities(false).map(|v| v.len()).unwrap_or(0);
    println!("[home-viewer] Desktop mode started (Tauri v2 frameless WebView2)");
    println!("[home-viewer] Database: {}", paths.db_path.display());
    println!("[home-viewer] Watchlist: {comm_count} communities");
    let _ = std::io::Write::flush(&mut std::io::stdout());
    let coordinator = Arc::new(SyncCoordinator::new(Arc::clone(&service)));
    let updater = UpdateManager::new(paths.clone());

    let startup_svc = Arc::clone(&service);
    let startup_coord = Arc::clone(&coordinator);

    tauri::Builder::default()
        .manage(AppState {
            service,
            coordinator,
            updater,
            paths,
        })
        .setup(move |app| {
            // Trigger silent non-blocking startup catch-up if today's data is missing
            std::thread::spawn(move || {
                if startup_svc.needs_today_sync().unwrap_or(false) {
                    startup_coord.start_async(None, false, "desktop_startup");
                }
            });
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.set_focus();
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_overview,
            cmd_list_cities,
            search_communities,
            discover_district_hot,
            batch_add_communities,
            get_community_history,
            get_community_listings,
            add_community,
            update_community,
            delete_community,
            start_sync,
            get_sync_status,
            get_source_config,
            update_source_config,
            update_source_cookies,
            test_source_cookie,
            probe_sources,
            sync_market_history,
            get_schedule_status,
            manage_schedule,
            cmd_get_desktop_status,
            manage_desktop_shortcut,
            get_app_update_status,
            check_app_update,
            download_app_update,
            install_app_update,
            export_data,
            set_window_theme,
            window_minimize,
            window_toggle_maximize,
            window_close,
            window_start_dragging,
            window_get_state,
            window_toggle_pin,
            open_external_url,
        ])
        .run(tauri::generate_context!())
        .expect("error while running HomeViewer Tauri application");
}
