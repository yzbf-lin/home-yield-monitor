#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use home_viewer_lib::config::{append_log, AppPaths, DEFAULT_HOST, DEFAULT_PORT, DEFAULT_SCHEDULE_TIME};
use home_viewer_lib::http_server::run_http_server;
use home_viewer_lib::presets::install_fuzhou_core_preset;
use home_viewer_lib::run_desktop_app;
use home_viewer_lib::scheduler::{
    get_windows_task_status, install_windows_task, trigger_windows_task_now, uninstall_windows_task,
};
use home_viewer_lib::service::{BatchAddItem, HomeViewerService};
use home_viewer_lib::shortcuts::{
    get_desktop_status, install_desktop_shortcuts, uninstall_desktop_shortcuts,
};
use home_viewer_lib::update::run_apply_update_helper;
use std::path::PathBuf;
use std::sync::Arc;

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // 0. Detached self-update helper mode (runs before DB/Tauri init so zero file locks are held)
    if has_flag(&args, "--apply-update") {
        let pid: u32 = arg_value(&args, "--pid")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let source = arg_value(&args, "--source").map(PathBuf::from);
        let target = arg_value(&args, "--target").map(PathBuf::from);
        let started = arg_value(&args, "--started").map(PathBuf::from);
        let log = arg_value(&args, "--log").map(PathBuf::from);
        let relaunch = !has_flag(&args, "--no-relaunch");
        if let (Some(src), Some(dst)) = (source, target) {
            let code = match run_apply_update_helper(
                pid,
                &src,
                &dst,
                started.as_deref(),
                log.as_deref(),
                relaunch,
            ) {
                Ok(()) => 0,
                Err(_) => 1,
            };
            std::process::exit(code);
        }
        std::process::exit(2);
    }

    let paths = AppPaths::resolve();

    // 1. Silent scheduled sync mode (invoked by Windows Task Scheduler with zero console popup)
    if has_flag(&args, "--sync-silent") || has_flag(&args, "--sync") {
        let force = has_flag(&args, "--force");
        let source_override = arg_value(&args, "--source");
        let trigger = if has_flag(&args, "--sync-silent") {
            "scheduled"
        } else {
            "cli"
        };
        let log_path = paths.daily_log_path();
        match HomeViewerService::new(paths.clone()) {
            Ok(svc) => {
                if let Some(ref src_mode) = source_override {
                    let _ = svc.update_source_config(&serde_json::json!({ "strategy": src_mode }));
                }
                match svc.sync_all(force, trigger, None) {
                    Ok(res) => {
                        if !has_flag(&args, "--sync-silent") {
                            println!("{}", serde_json::to_string_pretty(&res).unwrap_or_default());
                        }
                        let failed = res.get("failed").and_then(|v| v.as_u64()).unwrap_or(0);
                        std::process::exit(if failed == 0 { 0 } else { 1 });
                    }
                    Err(e) => {
                        append_log(&log_path, "ERROR", &format!("Sync crashed: {e}"));
                        std::process::exit(1);
                    }
                }
            }
            Err(e) => {
                append_log(&log_path, "ERROR", &format!("Service init crashed: {e}"));
                std::process::exit(1);
            }
        }
    }

    // 2. Built-in Rust HTTP dashboard preview server (`home-viewer.exe --serve [--port 8765]`)
    if has_flag(&args, "--serve") {
        let host = arg_value(&args, "--host").unwrap_or_else(|| DEFAULT_HOST.to_string());
        let port = arg_value(&args, "--port")
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(DEFAULT_PORT);
        let auto_catchup = !has_flag(&args, "--no-catchup");
        let svc = Arc::new(
            HomeViewerService::new(paths).expect("failed to initialize HomeViewerService"),
        );
        if let Err(e) = run_http_server(svc, Some(&host), Some(port), auto_catchup) {
            eprintln!("Server error: {e}");
            std::process::exit(1);
        }
        return;
    }

    // 3. Windows shortcut management
    if has_flag(&args, "--install-shortcut") {
        let res = install_desktop_shortcuts(
            &paths,
            true,
            has_flag(&args, "--start-menu"),
            has_flag(&args, "--desktop"),
        );
        println!("{}", serde_json::to_string_pretty(&res).unwrap_or_default());
        return;
    }
    if has_flag(&args, "--uninstall-shortcut") {
        let start_m = has_flag(&args, "--start-menu");
        let desk = has_flag(&args, "--desktop");
        let all = !start_m && !desk;
        let res = uninstall_desktop_shortcuts(&paths, all, start_m || all, desk || all);
        println!("{}", serde_json::to_string_pretty(&res).unwrap_or_default());
        return;
    }

    // 4. Windows Task Scheduler management
    if let Some(action) = arg_value(&args, "--schedule") {
        let res = match action.as_str() {
            "install" => {
                let time = arg_value(&args, "--time")
                    .unwrap_or_else(|| DEFAULT_SCHEDULE_TIME.to_string());
                install_windows_task(&paths, &time, !has_flag(&args, "--no-logon"))
            }
            "uninstall" => uninstall_windows_task(),
            "run-now" => trigger_windows_task_now(),
            _ => get_windows_task_status(&paths),
        };
        println!("{}", serde_json::to_string_pretty(&res).unwrap_or_default());
        return;
    }

    // 5. Preset import (`--preset fuzhou-core`)
    if let Some(preset_name) = arg_value(&args, "--preset") {
        if preset_name == "fuzhou-core" {
            let svc = HomeViewerService::new(paths).expect("init service");
            let res = install_fuzhou_core_preset(&svc).expect("install preset");
            println!("{}", serde_json::to_string_pretty(&res).unwrap_or_default());
        }
        return;
    }

    // 5b. Expand one or more districts to Top-N hot communities (`--expand-districts 高新区,仓山区 --city 福州 --limit 20 [--sync]`)
    if let Some(dist_csv) = arg_value(&args, "--expand-districts") {
        let city = arg_value(&args, "--city").unwrap_or_else(|| "福州".to_string());
        let limit: usize = arg_value(&args, "--limit")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(20)
            .clamp(5, 50);
        let do_sync = has_flag(&args, "--sync");
        let svc = HomeViewerService::new(paths).expect("init service");
        let mut report = Vec::new();
        let mut all_added_ids: Vec<i64> = Vec::new();

        for raw_dist in dist_csv.split(|c| c == ',' || c == '，') {
            let dist = raw_dist.trim();
            if dist.is_empty() {
                continue;
            }
            let existing = svc.db.list_communities(false).unwrap_or_default();
            let existing_distinct: std::collections::HashSet<String> = existing
                .iter()
                .filter(|c| c.district.trim() == dist)
                .map(|c| {
                    if !c.fang_newcode.is_empty() {
                        c.fang_newcode.clone()
                    } else {
                        c.search_keyword.clone()
                    }
                })
                .collect();
            let current_n = existing_distinct.len();
            let need = limit.saturating_sub(current_n);
            if need == 0 {
                report.push(serde_json::json!({
                    "district": dist,
                    "before": current_n,
                    "target": limit,
                    "added_count": 0,
                    "status": "already_at_target"
                }));
                continue;
            }
            let fetch_n = (limit + 14).min(55);
            match svc.discover_district_communities(&city, dist, fetch_n) {
                Ok(disc) => {
                    let cands = disc
                        .get("candidates")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    let batch_items: Vec<BatchAddItem> = cands
                        .into_iter()
                        .filter(|c| !c.get("already_monitored").and_then(|v| v.as_bool()).unwrap_or(false))
                        .take(need)
                        .map(|c| {
                            let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            let biz = c.get("bizcircle").and_then(|v| v.as_str()).unwrap_or("");
                            let yr = c.get("build_year").and_then(|v| v.as_str()).unwrap_or("");
                            let yr_str = if !yr.is_empty() { format!("{yr}年") } else { String::new() };
                            let notes = [biz, yr_str.as_str()]
                                .into_iter()
                                .filter(|s| !s.is_empty())
                                .collect::<Vec<_>>()
                                .join(" · ");
                            BatchAddItem {
                                display_name: name.clone(),
                                district: dist.to_string(),
                                search_keyword: name,
                                fang_newcode: c.get("fang_newcode").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                property_segment: "all".to_string(),
                                notes,
                            }
                        })
                        .collect();
                    match svc.batch_add_communities(&city, dist, batch_items, "all") {
                        Ok(res) => {
                            if let Some(ids) = res.get("added_ids").and_then(|v| v.as_array()) {
                                for id in ids.iter().filter_map(|x| x.as_i64()) {
                                    all_added_ids.push(id);
                                }
                            }
                            report.push(serde_json::json!({
                                "district": dist,
                                "before": current_n,
                                "target": limit,
                                "added_count": res.get("added_count"),
                                "skipped_count": res.get("skipped_count"),
                            }));
                        }
                        Err(e) => report.push(serde_json::json!({"district": dist, "error": e.to_string()})),
                    }
                }
                Err(e) => report.push(serde_json::json!({"district": dist, "error": e.to_string()})),
            }
        }

        let sync_res = if do_sync && !all_added_ids.is_empty() {
            match svc.sync_subset(Some(all_added_ids.clone()), None, false, "cli_expand", None, None) {
                Ok(v) => Some(v),
                Err(e) => Some(serde_json::json!({"error": e.to_string()})),
            }
        } else {
            None
        };

        let out = serde_json::json!({
            "city": city,
            "target_per_district": limit,
            "total_added": all_added_ids.len(),
            "districts": report,
            "sync": sync_res,
        });
        println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
        return;
    }

    // 5c. Sync official 12-month monthly price benchmarks (`--sync-history`)
    if has_flag(&args, "--sync-history") {
        let force = has_flag(&args, "--force") || true;
        let svc = HomeViewerService::new(paths).expect("init service");
        let res = svc
            .sync_market_price_history(force)
            .expect("sync market history");
        println!("{}", serde_json::to_string_pretty(&res).unwrap_or_default());
        return;
    }

    // 5d. Live multi-source connectivity & sample probe (`--probe-sources --city 福州 --keyword 中海寰宇`)
    if has_flag(&args, "--probe-sources") {
        let city = arg_value(&args, "--city").unwrap_or_else(|| "福州".to_string());
        let keyword = arg_value(&args, "--keyword").unwrap_or_else(|| "中海寰宇".to_string());
        let svc = HomeViewerService::new(paths).expect("init service");
        match svc.probe_sources(&city, &keyword) {
            Ok(res) => println!("{}", serde_json::to_string_pretty(&res).unwrap_or_default()),
            Err(e) => {
                eprintln!("Probe error: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    // 6. Status summary (`--status`)
    if has_flag(&args, "--status") {
        let out = serde_json::json!({
            "desktop": get_desktop_status(&paths),
            "schedule": get_windows_task_status(&paths),
        });
        println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
        return;
    }

    // Default: Launch native Tauri v2 WebView2 Desktop App!
    run_desktop_app(paths);
}
