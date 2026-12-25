use crate::app_ops::AppRuntime;
use crate::cities::list_cities;
use crate::config::{DEFAULT_HOST, DEFAULT_PORT};
use crate::scheduler::manage_schedule_action;
use crate::service::HomeViewerService;
use crate::shortcuts::{get_desktop_status, manage_desktop_shortcut_action};
use anyhow::Result;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, LazyLock};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

static RE_HIST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/api/communities/(\d+)/history$").unwrap());
static RE_LISTINGS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/api/communities/(\d+)/listings$").unwrap());
static RE_INSIGHTS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/api/communities/(\d+)/insights$").unwrap());
static RE_COMM_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/api/communities/(\d+)$").unwrap());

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
    let runtime = AppRuntime::from_service(service)?;

    if auto_catchup && runtime.service.needs_today_sync().unwrap_or(false) {
        runtime.coordinator.start_async(None, false, "web_startup");
    }

    let addr = format!("{bind_host}:{bind_port}");
    let server = Server::http(&addr).map_err(|e| anyhow::anyhow!("无法监听 {addr}: {e}"))?;
    runtime.log_startup_banner(
        &format!("HTTP server listening on http://{addr}"),
        Some(&format!("auto_catchup={auto_catchup}")),
    );

    for mut req in server.incoming_requests() {
        let rt = runtime.clone();
        let h = bind_host.clone();
        std::thread::spawn(move || {
            let method = req.method().as_str().to_string();
            let raw_url = req.url().to_string();
            let resp = handle_request(&mut req, &rt, &h, bind_port);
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

fn handle_request(
    req: &mut Request,
    runtime: &AppRuntime,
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
                return json_response(200, &get_desktop_status(&runtime.paths));
            }
            if path == "/api/desktop/behavior" {
                return json_response(200, &runtime.desktop_behavior_payload());
            }
            if path == "/api/app/update" {
                return json_response(200, &json!(runtime.updater.status()));
            }
            if path == "/api/overview" {
                let days = qs
                    .get("days")
                    .and_then(|s| s.parse::<i64>().ok())
                    .unwrap_or(30);
                return match runtime.overview_payload(days) {
                    Ok(data) => json_response(200, &data),
                    Err(e) => json_response(500, &json!({"error": e})),
                };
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
                return match runtime.service.search_communities(city, keyword, source) {
                    Ok(res) => json_response(200, &res),
                    Err(e) => json_response(400, &json!({"error": e.to_string()})),
                };
            }
            if path == "/api/insights" {
                return match runtime.market_insights_payload() {
                    Ok(data) => json_response(200, &data),
                    Err(e) => json_response(500, &json!({"error": e})),
                };
            }
            if path == "/api/alerts/config" {
                return json_response(200, &runtime.alert_config_payload());
            }
            if path == "/api/sources" {
                return json_response(200, &runtime.service.get_source_config_status());
            }
            if path == "/api/districts/hot" {
                let city = qs.get("city").map(|s| s.as_str()).unwrap_or("福州");
                let district = qs.get("district").map(|s| s.as_str()).unwrap_or("");
                let limit = qs
                    .get("limit")
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(20);
                return match runtime
                    .service
                    .discover_district_communities(city, district, limit)
                {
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
                return match runtime.community_history_payload(cid, days) {
                    Ok(data) => json_response(200, &data),
                    Err(e) => json_response(e.status_code(), &json!({"error": e.into_message()})),
                };
            }
            if let Some(caps) = RE_LISTINGS.captures(path) {
                let cid: i64 = caps[1].parse().unwrap_or(0);
                let snap_date = qs.get("date").map(|s| s.as_str());
                let ltype = qs.get("type").map(|s| s.as_str());
                let inc_ex = qs
                    .get("include_excluded")
                    .map(|s| matches!(s.as_str(), "1" | "true" | "yes"))
                    .unwrap_or(false);
                return match runtime.community_listings_payload(cid, snap_date, ltype, inc_ex) {
                    Ok(data) => json_response(200, &data),
                    Err(e) => json_response(500, &json!({"error": e})),
                };
            }
            if let Some(caps) = RE_INSIGHTS.captures(path) {
                let cid: i64 = caps[1].parse().unwrap_or(0);
                return match runtime.community_insights_payload(cid) {
                    Ok(data) => json_response(200, &data),
                    Err(e) => json_response(e.status_code(), &json!({"error": e.into_message()})),
                };
            }
            if path == "/api/sync/status" {
                return json_response(200, &json!(runtime.coordinator.status()));
            }
            if path == "/api/geo/city" {
                let city = qs.get("city").map(|s| s.as_str()).unwrap_or("");
                return match runtime.city_map_boundary_payload(city) {
                    Ok(data) => json_response(200, &data),
                    Err(e) => json_response(400, &json!({"error": e})),
                };
            }
            if path == "/api/geo/geocode-status" {
                return json_response(200, &json!(runtime.geocoder.status()));
            }
            if path == "/api/geo/tile" {
                let layer = qs.get("layer").map(|s| s.as_str()).unwrap_or("street");
                let z = qs.get("z").and_then(|s| s.parse::<u8>().ok()).unwrap_or(0);
                let x = qs.get("x").and_then(|s| s.parse::<u32>().ok()).unwrap_or(u32::MAX);
                let y = qs.get("y").and_then(|s| s.parse::<u32>().ok()).unwrap_or(u32::MAX);
                return match runtime.map_tile_payload(layer, z, x, y) {
                    Ok(tile) => bytes_response(
                        200,
                        tile.bytes,
                        tile.content_type,
                        &[
                            ("Cache-Control", "public, max-age=2592000, immutable"),
                            ("X-Tile-Cache", if tile.cached { "HIT" } else { "MISS" }),
                        ],
                    ),
                    Err(e) => json_response(400, &json!({"error": e})),
                };
            }
            if path == "/api/geo/tile-cache" {
                return json_response(200, &runtime.map_tile_cache_stats_payload());
            }
            if path == "/api/schedule" {
                return json_response(200, &runtime.schedule_status_payload());
            }
            if path == "/api/export" {
                let fmt = qs.get("format").map(|s| s.as_str()).unwrap_or("csv");
                let cid = qs.get("community_id").and_then(|s| s.parse::<i64>().ok());
                let days = qs
                    .get("days")
                    .and_then(|s| s.parse::<i64>().ok())
                    .unwrap_or(365);
                return match runtime.export_payload(fmt, cid, days) {
                    Ok(exp) => {
                        let disposition = format!("attachment; filename=\"{}\"", exp.filename);
                        bytes_response(
                            200,
                            exp.content.into_bytes(),
                            exp.content_type,
                            &[("Content-Disposition", disposition.as_str())],
                        )
                    }
                    Err(e) => json_response(500, &json!({"error": e})),
                };
            }
            if !path.starts_with("/api/") {
                return serve_static(&runtime.paths.frontend_dir, path);
            }
            json_response(404, &json!({"error": "Unknown API endpoint"}))
        }
        Method::Post => {
            let body = match read_json_body(req) {
                Ok(b) => b,
                Err(e) => return json_response(400, &json!({"error": e})),
            };
            if path == "/api/communities" {
                return match runtime.add_community_and_sync(&body, "web_add") {
                    Ok(res) => json_response(201, &res),
                    Err(e) => json_response(400, &json!({"error": e})),
                };
            }
            if path == "/api/communities/batch" {
                return match runtime.batch_add_and_sync(&body, "web_batch") {
                    Ok(res) => json_response(201, &res),
                    Err(e) => json_response(400, &json!({"error": e})),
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
                        Some(id) => runtime.service.sync_community(id, force, None),
                        None => runtime.service.sync_subset(
                            community_ids,
                            district.as_deref(),
                            force,
                            "web",
                            None,
                        ),
                    };
                    return match res {
                        Ok(r) => json_response(200, &json!({"started": true, "completed": true, "result": r})),
                        Err(e) => json_response(500, &json!({"error": e.to_string()})),
                    };
                }
                let started = runtime.coordinator.start_async_filtered(
                    cid,
                    district,
                    community_ids,
                    force,
                    "web",
                );
                return json_response(
                    200,
                    &json!({"started": started, "sync_state": runtime.coordinator.status()}),
                );
            }
            if path == "/api/alerts/config" {
                return match runtime.update_alert_config_payload(&body) {
                    Ok(res) => json_response(200, &res),
                    Err(e) => json_response(400, &json!({"error": e})),
                };
            }
            if path == "/api/alerts/test" {
                return match runtime.test_alert_delivery_payload() {
                    Ok(res) => json_response(200, &res),
                    Err(e) => json_response(500, &json!({"error": e})),
                };
            }
            if path == "/api/sources" {
                return match runtime.service.update_source_config(&body) {
                    Ok(res) => json_response(200, &res),
                    Err(e) => json_response(400, &json!({"error": e.to_string()})),
                };
            }
            if path == "/api/sources/cookies" {
                return match runtime.service.update_source_cookie(&body) {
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
                    .unwrap_or("");
                return match runtime.service.test_source_cookie(source_id, city, keyword) {
                    Ok(res) => json_response(200, &res),
                    Err(e) => json_response(400, &json!({"error": e.to_string()})),
                };
            }
            if path == "/api/sources/beike/verify" {
                let target = body.get("target").and_then(Value::as_str).unwrap_or("");
                let city = body.get("city").and_then(Value::as_str).unwrap_or("");
                let keyword = body.get("keyword").and_then(Value::as_str).unwrap_or("");
                return json_response(
                    200,
                    &runtime.verify_beike_access_payload(target, city, keyword),
                );
            }
            if path == "/api/sources/probe" {
                let city = body.get("city").and_then(|v| v.as_str()).unwrap_or("福州");
                let keyword = body.get("keyword").and_then(|v| v.as_str()).unwrap_or("");
                return match runtime.service.probe_sources(city, keyword) {
                    Ok(res) => json_response(200, &res),
                    Err(e) => json_response(400, &json!({"error": e.to_string()})),
                };
            }
            if path == "/api/app/update/check" {
                return match runtime.updater.check() {
                    Ok(st) => json_response(200, &json!(st)),
                    Err(e) => json_response(502, &json!({"error": e.to_string(), "status": runtime.updater.status()})),
                };
            }
            if path == "/api/app/update/download" {
                return match runtime.updater.download() {
                    Ok(st) => json_response(200, &json!(st)),
                    Err(e) => json_response(409, &json!({"error": e.to_string(), "status": runtime.updater.status()})),
                };
            }
            if path == "/api/app/update/install" {
                return match runtime.install_update_and_schedule_exit(|| std::process::exit(0)) {
                    Ok(payload) => json_response(200, &payload),
                    Err(e) => json_response(409, &json!({"error": e, "status": runtime.updater.status()})),
                };
            }
            if path == "/api/history/sync" {
                let force = body.get("force").and_then(|v| v.as_bool()).unwrap_or(true);
                return match runtime.service.sync_market_price_history(force) {
                    Ok(res) => json_response(200, &res),
                    Err(e) => json_response(500, &json!({"error": e.to_string()})),
                };
            }
            if path == "/api/desktop/shortcut" {
                return match manage_desktop_shortcut_action(&runtime.paths, &body) {
                    Ok(res) => json_response(200, &res),
                    Err(e) => json_response(400, &json!({"error": e})),
                };
            }
            if path == "/api/desktop/behavior" {
                return match runtime.update_desktop_behavior_payload(&body) {
                    Ok(res) => json_response(200, &res),
                    Err(e) => json_response(400, &json!({"error": e})),
                };
            }
            if path == "/api/schedule" {
                return match manage_schedule_action(&runtime.paths, &body) {
                    Ok(res) => json_response(200, &res),
                    Err(e) => json_response(400, &json!({"error": e})),
                };
            }
            if path == "/api/geo/geocode" {
                let cid = body.get("community_id").and_then(Value::as_i64).unwrap_or(0);
                let force = body.get("force").and_then(Value::as_bool).unwrap_or(false);
                return match runtime.geocode_community_payload(cid, force) {
                    Ok(res) => json_response(200, &res),
                    Err(e) => json_response(e.status_code(), &json!({"error": e.into_message()})),
                };
            }
            if path == "/api/geo/geocode-batch" {
                let city = body
                    .get("city")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let force = body.get("force").and_then(Value::as_bool).unwrap_or(false);
                return json_response(200, &runtime.start_geocode_batch_payload(city, force));
            }
            if path == "/api/geo/tile-cache/clear" {
                return match runtime.clear_map_tile_cache_payload() {
                    Ok(res) => json_response(200, &res),
                    Err(e) => json_response(500, &json!({"error": e})),
                };
            }
            json_response(404, &json!({"error": "Unknown API endpoint"}))
        }
        Method::Patch => {
            let Some(caps) = RE_COMM_ID.captures(path) else {
                return json_response(404, &json!({"error": "Unknown endpoint"}));
            };
            let cid: i64 = caps[1].parse().unwrap_or(0);
            let body = match read_json_body(req) {
                Ok(b) => b,
                Err(e) => return json_response(400, &json!({"error": e})),
            };
            match runtime.service.update_community_and_recalc(cid, &body) {
                Ok(res) => json_response(200, &res),
                Err(e) => {
                    let msg = e.to_string();
                    let status = if msg == "小区不存在" { 404 } else { 400 };
                    json_response(status, &json!({"error": msg}))
                }
            }
        }
        Method::Delete => {
            let Some(caps) = RE_COMM_ID.captures(path) else {
                return json_response(404, &json!({"error": "Unknown endpoint"}));
            };
            let cid: i64 = caps[1].parse().unwrap_or(0);
            match runtime.delete_community_payload(cid) {
                Ok(res) => json_response(200, &res),
                Err(e) => json_response(e.status_code(), &json!({"error": e.into_message()})),
            }
        }
        _ => json_response(405, &json!({"error": "Method not allowed"})),
    }
}
