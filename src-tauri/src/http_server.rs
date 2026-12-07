use crate::cities::list_cities;
use crate::config::{AppPaths, DEFAULT_HOST, DEFAULT_PORT};
use crate::scheduler::{
    get_windows_task_status, install_windows_task, read_recent_logs, trigger_windows_task_now,
    uninstall_windows_task,
};
use crate::service::{AddCommunityInput, BatchAddItem, HomeViewerService, SyncCoordinator};
use crate::shortcuts::{
    get_desktop_status, install_desktop_shortcuts, uninstall_desktop_shortcuts,
};
use crate::update::UpdateManager;
use anyhow::Result;
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

static RE_HIST: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^/api/communities/(\d+)/history$").unwrap());
static RE_LISTINGS: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^/api/communities/(\d+)/listings$").unwrap());
static RE_COMM_ID: Lazy<Regex> = Lazy::new(|| Regex::new(r"^/api/communities/(\d+)$").unwrap());

fn parse_query(raw_url: &str) -> (&str, HashMap<String, String>) {
    let mut map = HashMap::new();
    let Some((path, qs)) = raw_url.split_once('?') else {
        return (raw_url, map);
    };
    for (k, v) in url::form_urlencoded::parse(qs.as_bytes()) {
        map.insert(k.into_owned(), v.into_owned());
    }
    (path, map)
}

fn json_response(status: u16, payload: &Value) -> Response<std::io::Cursor<Vec<u8>>> {
    let body = serde_json::to_vec(payload).unwrap_or_else(|_| b"{}".to_vec());
    let mut resp = Response::from_data(body).with_status_code(StatusCode(status));
    if let Ok(h) = Header::from_bytes(&b"Content-Type"[..], &b"application/json; charset=utf-8"[..]) {
        resp.add_header(h);
    }
    if let Ok(h) = Header::from_bytes(&b"Cache-Control"[..], &b"no-store"[..]) {
        resp.add_header(h);
    }
    resp
}

fn bytes_response(
    status: u16,
    data: Vec<u8>,
    content_type: &str,
    extra_headers: &[(&str, &str)],
) -> Response<std::io::Cursor<Vec<u8>>> {
    let mut resp = Response::from_data(data).with_status_code(StatusCode(status));
    if let Ok(h) = Header::from_bytes(&b"Content-Type"[..], content_type.as_bytes()) {
        resp.add_header(h);
    }
    for (k, v) in extra_headers {
        if let Ok(h) = Header::from_bytes(k.as_bytes(), v.as_bytes()) {
            resp.add_header(h);
        }
    }
    resp
}

fn read_json_body(req: &mut Request) -> Result<Value, String> {
    let mut buf = String::new();
    req.as_reader()
        .read_to_string(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(&buf).map_err(|e| format!("Invalid JSON: {e}"))
}

fn content_type_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "application/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json; charset=utf-8",
        "svg" => "image/svg+xml; charset=utf-8",
        "png" => "image/png",
        "ico" => "image/x-icon",
        _ => "application/octet-stream",
    }
}

fn serve_static(frontend_dir: &Path, req_path: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    let rel = req_path.trim_start_matches('/');
    let rel = if rel.is_empty() { "index.html" } else { rel };
    let Ok(base) = frontend_dir.canonicalize() else {
        return json_response(404, &json!({"error": "Frontend directory missing"}));
    };
    let target = base.join(rel);
    let Ok(resolved) = target.canonicalize() else {
        return json_response(404, &json!({"error": "Not found"}));
    };
    if !resolved.starts_with(&base) || !resolved.is_file() {
        return json_response(404, &json!({"error": "Not found"}));
    }
    match fs::read(&resolved) {
        Ok(bytes) => bytes_response(200, bytes, content_type_for(&resolved), &[]),
        Err(e) => json_response(500, &json!({"error": e.to_string()})),
    }
}

pub fn run_http_server(
    service: Arc<HomeViewerService>,
    host: Option<&str>,
    port: Option<u16>,
    auto_catchup: bool,
) -> Result<()> {
    let bind_host = host.unwrap_or(DEFAULT_HOST).to_string();
    let bind_port = port.unwrap_or(DEFAULT_PORT);
    service.ensure_default_watchlist()?;
    let coordinator = Arc::new(SyncCoordinator::new(Arc::clone(&service)));
    let updater = UpdateManager::new(service.paths.clone());

    if auto_catchup && service.needs_today_sync().unwrap_or(false) {
        coordinator.start_async(None, false, "web_startup");
    }

    let addr = format!("{bind_host}:{bind_port}");
    let server = Server::http(&addr).map_err(|e| anyhow::anyhow!("无法监听 {addr}: {e}"))?;
    let paths: AppPaths = service.paths.clone();
    let comm_count = service.db.list_communities(false).map(|v| v.len()).unwrap_or(0);
    println!("[home-viewer] HTTP server listening on http://{addr}");
    println!("[home-viewer] Database: {}", paths.db_path.display());
    println!(
        "[home-viewer] Watchlist: {comm_count} communities (auto_catchup={auto_catchup})"
    );
    let _ = std::io::Write::flush(&mut std::io::stdout());

    for mut req in server.incoming_requests() {
        let svc = Arc::clone(&service);
        let coord = Arc::clone(&coordinator);
        let upd = Arc::clone(&updater);
        let p = paths.clone();
        let h = bind_host.clone();
        std::thread::spawn(move || {
            let method = req.method().as_str().to_string();
            let raw_url = req.url().to_string();
            let resp = handle_request(&mut req, &svc, &coord, &upd, &p, &h, bind_port);
            let status = resp.status_code().0;
            if raw_url.starts_with("/api/") && (method != "GET" || status >= 400) {
                println!("[home-viewer] {method} {raw_url} -> {status}");
                let _ = std::io::Write::flush(&mut std::io::stdout());
            }
            let _ = req.respond(resp);
        });
    }
    Ok(())
}

fn parse_opt_f64_val(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn parse_str_vec_val(v: Option<&Value>) -> Option<Vec<String>> {
    let arr = v?.as_array()?;
    Some(
        arr.iter()
            .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect(),
    )
}

fn parse_int_vec_val(v: Option<&Value>) -> Option<Vec<i32>> {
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

fn handle_request(
    req: &mut Request,
    service: &HomeViewerService,
    coordinator: &SyncCoordinator,
    updater: &UpdateManager,
    paths: &AppPaths,
    host: &str,
    port: u16,
) -> Response<std::io::Cursor<Vec<u8>>> {
    let raw_url = req.url().to_string();
    let (path, qs) = parse_query(&raw_url);
    let method = req.method().clone();

    match method {
        Method::Get => {
            if path == "/api/health" {
                return json_response(
                    200,
                    &json!({
                        "ok": true,
                        "app": "home_viewer",
                        "runtime": "rust-tauri",
                        "pid": std::process::id(),
                        "host": host,
                        "port": port,
                    }),
                );
            }
            if path == "/api/desktop/status" {
                return json_response(200, &get_desktop_status(paths));
            }
            if path == "/api/app/update" {
                return json_response(200, &json!(updater.status()));
            }
            if path == "/api/overview" {
                let days = qs
                    .get("days")
                    .and_then(|s| s.parse::<i64>().ok())
                    .unwrap_or(30);
                match service.get_overview(days) {
                    Ok(mut data) => {
                        if let Some(obj) = data.as_object_mut() {
                            obj.insert("sync_state".into(), json!(coordinator.status()));
                            obj.insert("schedule".into(), get_windows_task_status(paths));
                        }
                        return json_response(200, &data);
                    }
                    Err(e) => return json_response(500, &json!({"error": e.to_string()})),
                }
            }
            if path == "/api/cities" {
                let q = qs.get("q").map(|s| s.as_str()).unwrap_or("");
                let limit = qs
                    .get("limit")
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(40);
                return json_response(200, &json!({"cities": list_cities(q, limit)}));
            }
            if path == "/api/search" {
                let city = qs.get("city").map(|s| s.as_str()).unwrap_or("");
                let keyword = qs.get("keyword").map(|s| s.as_str()).unwrap_or("");
                let source = qs.get("source").map(|s| s.as_str());
                return match service.search_communities(city, keyword, source) {
                    Ok(res) => json_response(200, &res),
                    Err(e) => json_response(400, &json!({"error": e.to_string()})),
                };
            }
            if path == "/api/sources" {
                return json_response(200, &service.get_source_config_status());
            }
            if path == "/api/districts/hot" {
                let city = qs.get("city").map(|s| s.as_str()).unwrap_or("福州");
                let district = qs.get("district").map(|s| s.as_str()).unwrap_or("");
                let limit = qs
                    .get("limit")
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(20);
                return match service.discover_district_communities(city, district, limit) {
                    Ok(res) => json_response(200, &res),
                    Err(e) => json_response(400, &json!({"error": e.to_string()})),
                };
            }
            if let Some(caps) = RE_HIST.captures(path) {
                let cid: i64 = caps[1].parse().unwrap_or(0);
                let days = qs
                    .get("days")
                    .and_then(|s| s.parse::<i64>().ok())
                    .unwrap_or(90);
                match service.db.get_community(cid) {
                    Ok(Some(comm)) => match service.db.get_snapshots_history(cid, days) {
                        Ok(history) => {
                            return json_response(200, &json!({"community": comm, "history": history}))
                        }
                        Err(e) => return json_response(500, &json!({"error": e.to_string()})),
                    },
                    Ok(None) => return json_response(404, &json!({"error": "小区不存在"})),
                    Err(e) => return json_response(500, &json!({"error": e.to_string()})),
                }
            }
            if let Some(caps) = RE_LISTINGS.captures(path) {
                let cid: i64 = caps[1].parse().unwrap_or(0);
                let snap_date = qs.get("date").map(|s| s.as_str());
                let ltype = qs.get("type").map(|s| s.as_str());
                let inc_ex = qs
                    .get("include_excluded")
                    .map(|s| matches!(s.as_str(), "1" | "true" | "yes"))
                    .unwrap_or(false);
                return match service
                    .db
                    .get_listings_for_snapshot(cid, snap_date, ltype, inc_ex)
                {
                    Ok(rows) => json_response(
                        200,
                        &json!({"community_id": cid, "count": rows.len(), "listings": rows}),
                    ),
                    Err(e) => json_response(500, &json!({"error": e.to_string()})),
                };
            }
            if path == "/api/sync/status" {
                return json_response(200, &json!(coordinator.status()));
            }
            if path == "/api/schedule" {
                let mut st = get_windows_task_status(paths);
                if let Some(obj) = st.as_object_mut() {
                    obj.insert("recent_logs".into(), json!(read_recent_logs(paths, 60)));
                }
                return json_response(200, &st);
            }
            if path == "/api/export" {
                let fmt = qs.get("format").map(|s| s.as_str()).unwrap_or("csv");
                let cid = qs.get("community_id").and_then(|s| s.parse::<i64>().ok());
                let days = qs
                    .get("days")
                    .and_then(|s| s.parse::<i64>().ok())
                    .unwrap_or(365);
                return match service.export_data(fmt, cid, days) {
                    Ok(content) => {
                        if fmt.eq_ignore_ascii_case("json") {
                            bytes_response(
                                200,
                                content.into_bytes(),
                                "application/json; charset=utf-8",
                                &[("Content-Disposition", "attachment; filename=\"home_viewer_export.json\"")],
                            )
                        } else {
                            bytes_response(
                                200,
                                content.into_bytes(),
                                "text/csv; charset=utf-8",
                                &[("Content-Disposition", "attachment; filename=\"home_viewer_export.csv\"")],
                            )
                        }
                    }
                    Err(e) => json_response(500, &json!({"error": e.to_string()})),
                };
            }
            if !path.starts_with("/api/") {
                return serve_static(&paths.frontend_dir, path);
            }
            json_response(404, &json!({"error": "Unknown API endpoint"}))
        }
        Method::Post => {
            let body = match read_json_body(req) {
                Ok(b) => b,
                Err(e) => return json_response(400, &json!({"error": e})),
            };
            if path == "/api/communities" {
                let input = AddCommunityInput {
                    city: body.get("city").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    display_name: body.get("display_name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    district: body.get("district").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    search_keyword: body.get("search_keyword").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    fang_newcode: body.get("fang_newcode").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    source_preference: body.get("source_preference").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    match_keywords: parse_str_vec_val(body.get("match_keywords")),
                    exclude_keywords: parse_str_vec_val(body.get("exclude_keywords")),
                    property_segment: body.get("property_segment").and_then(|v| v.as_str()).unwrap_or("all").to_string(),
                    min_area: parse_opt_f64_val(body.get("min_area")),
                    max_area: parse_opt_f64_val(body.get("max_area")),
                    room_counts: parse_int_vec_val(body.get("room_counts")),
                    title_include_keywords: parse_str_vec_val(body.get("title_include_keywords")),
                    title_exclude_keywords: parse_str_vec_val(body.get("title_exclude_keywords")),
                    dedup_similar: body.get("dedup_similar").and_then(|v| v.as_bool()).unwrap_or(true),
                    sale_discount_pct: parse_opt_f64_val(body.get("sale_discount_pct")),
                    vacancy_months: parse_opt_f64_val(body.get("vacancy_months")),
                    annual_holding_cost_sqm: parse_opt_f64_val(body.get("annual_holding_cost_sqm")),
                    tx_cost_pct: parse_opt_f64_val(body.get("tx_cost_pct")),
                    notes: body.get("notes").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    auto_discover: body.get("auto_discover").and_then(|v| v.as_bool()).unwrap_or(true),
                    sync_now: false,
                };
                let want_sync = body.get("sync_now").and_then(|v| v.as_bool()).unwrap_or(true);
                return match service.add_community(input) {
                    Ok(mut res) => {
                        if want_sync {
                            if let Some(cid) = res.get("community").and_then(|c| c.get("id")).and_then(|v| v.as_i64()) {
                                let started = coordinator.start_async(Some(cid), true, "web_add");
                                if let Some(obj) = res.as_object_mut() {
                                    obj.insert("sync_started".into(), json!(started));
                                }
                            }
                        }
                        json_response(201, &res)
                    }
                    Err(e) => json_response(400, &json!({"error": e.to_string()})),
                };
            }
            if path == "/api/communities/batch" {
                let city = body.get("city").and_then(|v| v.as_str()).unwrap_or("福州");
                let default_district = body.get("district").and_then(|v| v.as_str()).unwrap_or("");
                let default_segment = body
                    .get("property_segment")
                    .and_then(|v| v.as_str())
                    .unwrap_or("all");
                let want_sync = body.get("sync_now").and_then(|v| v.as_bool()).unwrap_or(true);
                let raw_items = body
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
                return match service.batch_add_communities(city, default_district, items, default_segment) {
                    Ok(mut res) => {
                        if want_sync {
                            let added_ids: Vec<i64> = res
                                .get("added_ids")
                                .and_then(|v| v.as_array())
                                .map(|arr| arr.iter().filter_map(|x| x.as_i64()).collect())
                                .unwrap_or_default();
                            if !added_ids.is_empty() {
                                let started = coordinator.start_async_filtered(
                                    None,
                                    None,
                                    Some(added_ids),
                                    false,
                                    "web_batch",
                                );
                                if let Some(obj) = res.as_object_mut() {
                                    obj.insert("sync_started".into(), json!(started));
                                    obj.insert("sync_state".into(), json!(coordinator.status()));
                                }
                            }
                        }
                        json_response(201, &res)
                    }
                    Err(e) => json_response(400, &json!({"error": e.to_string()})),
                };
            }
            if path == "/api/sync" {
                let cid = body.get("community_id").and_then(|v| v.as_i64());
                let district = body
                    .get("district")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let community_ids: Option<Vec<i64>> = body
                    .get("community_ids")
                    .and_then(|v| v.as_array())
                    .map(|arr| arr.iter().filter_map(|x| x.as_i64()).collect())
                    .filter(|v: &Vec<i64>| !v.is_empty());
                let force = body.get("force").and_then(|v| v.as_bool()).unwrap_or(true);
                let wait = body.get("wait").and_then(|v| v.as_bool()).unwrap_or(false);
                if wait {
                    let res = match cid {
                        Some(id) => service.sync_community(id, force, None),
                        None => service.sync_subset(community_ids, district.as_deref(), force, "web", None, None),
                    };
                    return match res {
                        Ok(r) => json_response(200, &json!({"started": true, "completed": true, "result": r})),
                        Err(e) => json_response(500, &json!({"error": e.to_string()})),
                    };
                }
                let started =
                    coordinator.start_async_filtered(cid, district, community_ids, force, "web");
                return json_response(200, &json!({"started": started, "sync_state": coordinator.status()}));
            }
            if path == "/api/sources" {
                return match service.update_source_config(&body) {
                    Ok(res) => json_response(200, &res),
                    Err(e) => json_response(400, &json!({"error": e.to_string()})),
                };
            }
            if path == "/api/sources/cookies" {
                return match service.update_source_cookie(&body) {
                    Ok(res) => json_response(200, &res),
                    Err(e) => json_response(400, &json!({"error": e.to_string()})),
                };
            }
            if path == "/api/sources/cookies/test" {
                let source_id = body
                    .get("source_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let city = body.get("city").and_then(|v| v.as_str()).unwrap_or("福州");
                let keyword = body
                    .get("keyword")
                    .and_then(|v| v.as_str())
                    .unwrap_or("中海寰宇");
                return match service.test_source_cookie(source_id, city, keyword) {
                    Ok(res) => json_response(200, &res),
                    Err(e) => json_response(400, &json!({"error": e.to_string()})),
                };
            }
            if path == "/api/sources/probe" {
                let city = body.get("city").and_then(|v| v.as_str()).unwrap_or("福州");
                let keyword = body.get("keyword").and_then(|v| v.as_str()).unwrap_or("");
                return match service.probe_sources(city, keyword) {
                    Ok(res) => json_response(200, &res),
                    Err(e) => json_response(400, &json!({"error": e.to_string()})),
                };
            }
            if path == "/api/app/update/check" {
                return match updater.check() {
                    Ok(st) => json_response(200, &json!(st)),
                    Err(e) => json_response(502, &json!({"error": e.to_string(), "status": updater.status()})),
                };
            }
            if path == "/api/app/update/download" {
                return match updater.download() {
                    Ok(st) => json_response(200, &json!(st)),
                    Err(e) => json_response(409, &json!({"error": e.to_string(), "status": updater.status()})),
                };
            }
            if path == "/api/app/update/install" {
                return match updater.install() {
                    Ok(st) => {
                        let need_exit = st.restart_required;
                        let resp = json_response(200, &json!(st));
                        if need_exit {
                            std::thread::spawn(|| {
                                std::thread::sleep(std::time::Duration::from_millis(350));
                                std::process::exit(0);
                            });
                        }
                        resp
                    }
                    Err(e) => json_response(409, &json!({"error": e.to_string(), "status": updater.status()})),
                };
            }
            if path == "/api/history/sync" {
                let force = body.get("force").and_then(|v| v.as_bool()).unwrap_or(true);
                return match service.sync_market_price_history(force) {
                    Ok(res) => json_response(200, &res),
                    Err(e) => json_response(500, &json!({"error": e.to_string()})),
                };
            }
            if path == "/api/desktop/shortcut" {
                let action = body.get("action").and_then(|v| v.as_str()).unwrap_or("install");
                let res = match action {
                    "install" => install_desktop_shortcuts(
                        paths,
                        body.get("workspace").and_then(|v| v.as_bool()).unwrap_or(true),
                        body.get("start_menu").and_then(|v| v.as_bool()).unwrap_or(false),
                        body.get("desktop").and_then(|v| v.as_bool()).unwrap_or(false),
                    ),
                    "uninstall" => uninstall_desktop_shortcuts(
                        paths,
                        body.get("workspace").and_then(|v| v.as_bool()).unwrap_or(false),
                        body.get("start_menu").and_then(|v| v.as_bool()).unwrap_or(true),
                        body.get("desktop").and_then(|v| v.as_bool()).unwrap_or(true),
                    ),
                    other => return json_response(400, &json!({"error": format!("不支持的动作: {other}")})),
                };
                return json_response(200, &res);
            }
            if path == "/api/schedule" {
                let action = body.get("action").and_then(|v| v.as_str()).unwrap_or("install");
                let res = match action {
                    "install" => install_windows_task(
                        paths,
                        body.get("time").and_then(|v| v.as_str()).unwrap_or("09:30"),
                        body.get("include_logon_catchup").and_then(|v| v.as_bool()).unwrap_or(true),
                    ),
                    "uninstall" => uninstall_windows_task(),
                    "run-now" => trigger_windows_task_now(),
                    other => return json_response(400, &json!({"error": format!("不支持的动作: {other}")})),
                };
                return json_response(200, &res);
            }
            json_response(404, &json!({"error": "Unknown API endpoint"}))
        }
        Method::Patch => {
            let Some(caps) = RE_COMM_ID.captures(path) else {
                return json_response(404, &json!({"error": "Unknown endpoint"}));
            };
            let cid: i64 = caps[1].parse().unwrap_or(0);
            let body = match read_json_body(req) {
                Ok(Value::Object(m)) => m,
                Ok(_) => Map::new(),
                Err(e) => return json_response(400, &json!({"error": e})),
            };
            let need_recalc = [
                "sale_discount_pct",
                "vacancy_months",
                "annual_holding_cost_sqm",
                "tx_cost_pct",
            ]
            .iter()
            .any(|k| body.contains_key(*k));

            match service.db.update_community(cid, &body) {
                Ok(Some(updated)) => {
                    let recalc = if need_recalc {
                        service.recalculate_net_yield_history(cid).unwrap_or(0)
                    } else {
                        0
                    };
                    json_response(200, &json!({"community": updated, "recalculated_snapshots": recalc}))
                }
                Ok(None) => json_response(404, &json!({"error": "小区不存在"})),
                Err(e) => json_response(400, &json!({"error": e.to_string()})),
            }
        }
        Method::Delete => {
            let Some(caps) = RE_COMM_ID.captures(path) else {
                return json_response(404, &json!({"error": "Unknown endpoint"}));
            };
            let cid: i64 = caps[1].parse().unwrap_or(0);
            match service.db.delete_community(cid) {
                Ok(true) => json_response(200, &json!({"deleted": true, "id": cid})),
                Ok(false) => json_response(404, &json!({"error": "小区不存在"})),
                Err(e) => json_response(500, &json!({"error": e.to_string()})),
            }
        }
        _ => json_response(405, &json!({"error": "Method not allowed"})),
    }
}
