use super::HomeViewerService;
use crate::analytics::{compute_daily_snapshot, compute_source_breakdown, SnapshotContext};
use crate::config::{append_log, now_iso, today_str};
use crate::models::Community;
use crate::sources::{PlatformProgress, RawSourcePool, SourceAlert, SourceConfig};
use anyhow::{anyhow, Result};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::thread;

impl HomeViewerService {
    pub fn save_community_snapshot_from_pool(
        &self,
        comm: &Community,
        pool: &RawSourcePool,
        global_cfg: &SourceConfig,
        target_date: &str,
        fetched_at: &str,
    ) -> Result<Value> {
        let cid = comm.id.unwrap_or(0);
        let assembled = self.sources.assemble_for_community(pool, comm, global_cfg);

        let mut errors: Vec<String> = Vec::new();
        errors.extend(assembled.sale.errors);
        errors.extend(assembled.rent.errors);

        let mut extra = Map::new();
        extra.insert("source_strategy".into(), json!(assembled.strategy));
        extra.insert("sale_fetch".into(), assembled.sale.meta);
        extra.insert("rent_fetch".into(), assembled.rent.meta);
        extra.insert("fetch_errors".into(), json!(errors));

        let (mut snap, stored_listings) = compute_daily_snapshot(
            comm,
            target_date,
            fetched_at,
            assembled.sale.listings,
            assembled.rent.listings,
            SnapshotContext {
                benchmark: assembled.benchmark.as_ref(),
                lianjia_benchmark: assembled.lianjia.as_ref(),
                extra_meta: Some(extra),
            },
        );
        let breakdown = compute_source_breakdown(&stored_listings);
        if let Some(obj) = snap.source_meta.as_object_mut() {
            obj.insert("source_breakdown".into(), breakdown);
        }
        if !errors.is_empty() && snap.error_message.is_empty() {
            snap.error_message = errors.join("；");
        }

        if snap.status == "failed" {
            if let Some(existing) = self.db.get_snapshot(cid, target_date)? {
                if existing.status == "ok" || existing.status == "partial" {
                    let warn_msg = if snap.error_message.is_empty() {
                        "本次重采未获有效样本，已自动保留当日已有正常快照".to_string()
                    } else {
                        format!(
                            "本次重采异常（{}），已自动保留当日已有正常快照",
                            snap.error_message
                        )
                    };
                    append_log(
                        &self.paths.daily_log_path(),
                        "WARN",
                        &format!("#{cid} ({}): {warn_msg}", comm.display_name),
                    );
                    return Ok(json!({
                        "community_id": cid,
                        "display_name": comm.display_name,
                        "snapshot_date": target_date,
                        "skipped": false,
                        "preserved_existing": true,
                        "status": existing.status,
                        "warning": warn_msg,
                        "snapshot": existing,
                    }));
                }
            }
        }

        let saved = self.db.save_snapshot(snap, &stored_listings)?;
        if let Some(ref bm) = assembled.benchmark {
            let allow_coord = comm.geo_source != "manual";
            let (lat, lng, src) = if allow_coord && bm.latitude.is_some() && bm.longitude.is_some() {
                (
                    bm.latitude,
                    bm.longitude,
                    if bm.source.is_empty() { "xingfuli" } else { bm.source.as_str() },
                )
            } else {
                (None, None, "")
            };
            let addr = if comm.geo_address.is_empty() { bm.address.as_str() } else { "" };
            let biz = if comm.geo_bizcircle.is_empty() { bm.bizcircle.as_str() } else { "" };
            if lat.is_some() || !addr.is_empty() || !biz.is_empty() {
                let _ = self.db.update_community_geo(cid, lat, lng, src, addr, biz);
            }
        }
        Ok(json!({
            "community_id": cid,
            "display_name": comm.display_name,
            "snapshot_date": target_date,
            "skipped": false,
            "preserved_existing": false,
            "status": saved.status,
            "snapshot": saved,
        }))
    }

    pub fn sync_community(
        &self,
        community_id: i64,
        force: bool,
        snapshot_date: Option<&str>,
    ) -> Result<Value> {
        self.sync_community_with_progress(community_id, force, snapshot_date, None)
    }

    fn sync_community_with_progress(
        &self,
        community_id: i64,
        force: bool,
        snapshot_date: Option<&str>,
        progress_state: Option<&Arc<Mutex<SyncState>>>,
    ) -> Result<Value> {
        let comm = self
            .db
            .get_community(community_id)?
            .ok_or_else(|| anyhow!("小区 ID={community_id} 不存在"))?;

        let target_date = snapshot_date
            .map(|s| s.to_string())
            .unwrap_or_else(today_str);

        if !force {
            if let Some(existing) = self.db.get_snapshot(community_id, &target_date)? {
                if existing.status == "ok" {
                    return Ok(json!({
                        "community_id": community_id,
                        "display_name": comm.display_name,
                        "snapshot_date": target_date,
                        "skipped": true,
                        "status": "ok",
                        "snapshot": existing,
                    }));
                }
            }
        }

        let global_cfg = self.load_source_config();
        let fetched_at = now_iso();
        let mut five8_budget_used = 0usize;
        let pool = self.sources.fetch_batch_separated_with_budget(
            std::slice::from_ref(&comm),
            &global_cfg,
            &mut five8_budget_used,
            |phase, p_prog, alerts| {
                if let Some(st_arc) = progress_state {
                    let mut g = st_arc.lock().unwrap_or_else(|e| e.into_inner());
                    g.phase = phase.to_string();
                    g.platform_progress = p_prog.clone();
                    g.source_alerts = alerts;
                    g.source_health = self.sources.telemetry.snapshot_summary_json();
                    g.message = format_live_progress_message(phase, &comm.display_name, &p_prog);
                }
            },
        );
        self.persist_source_telemetry();
        self.save_community_snapshot_from_pool(&comm, &pool, &global_cfg, &target_date, &fetched_at)
    }

    pub fn sync_market_price_history(&self, force: bool) -> Result<Value> {
        let communities = self.db.list_communities(false)?;
        let today = today_str();
        let mut by_city: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        for c in &communities {
            by_city
                .entry((c.city_code.clone(), c.city.clone()))
                .or_default()
                .push(c.district.clone());
        }

        let mut synced_scopes = 0usize;
        let mut total_points = 0usize;
        let mut skipped_cities = 0usize;

        for ((city_code, city_name), dists) in by_city {
            if !force && self.db.has_market_history_today(&city_code, &today).unwrap_or(false) {
                skipped_cities += 1;
                continue;
            }
            if let Ok(series_list) = self
                .sources
                .fetch_market_price_history(&city_code, &dists)
            {
                for (scope, label, pts) in series_list {
                    let n = self.db.upsert_market_price_history(
                        &city_code,
                        &city_name,
                        &scope,
                        &pts,
                        &label,
                    )?;
                    if n > 0 {
                        synced_scopes += 1;
                        total_points += n;
                    }
                }
            }
        }

        let history = self.db.get_market_price_history(None, 12)?;
        Ok(json!({
            "synced_scopes": synced_scopes,
            "total_points": total_points,
            "skipped_cities": skipped_cities,
            "market_price_history": history,
        }))
    }

    pub fn sync_all(
        &self,
        force: bool,
        trigger_type: &str,
        snapshot_date: Option<&str>,
    ) -> Result<Value> {
        self.sync_subset_with_progress(None, None, force, trigger_type, snapshot_date, None)
    }

    pub(crate) fn sync_subset(
        &self,
        community_ids: Option<Vec<i64>>,
        district: Option<&str>,
        force: bool,
        trigger_type: &str,
        snapshot_date: Option<&str>,
    ) -> Result<Value> {
        self.sync_subset_with_progress(
            community_ids,
            district,
            force,
            trigger_type,
            snapshot_date,
            None,
        )
    }

    fn sync_subset_with_progress(
        &self,
        community_ids: Option<Vec<i64>>,
        district: Option<&str>,
        force: bool,
        trigger_type: &str,
        snapshot_date: Option<&str>,
        progress_state: Option<&Arc<Mutex<SyncState>>>,
    ) -> Result<Value> {
        self.ensure_default_watchlist()?;
        let mut communities = self.db.list_communities(true)?;
        if let Some(ids) = community_ids {
            let id_set: HashSet<i64> = ids.into_iter().collect();
            communities.retain(|c| c.id.map(|id| id_set.contains(&id)).unwrap_or(false));
        } else if let Some(dist) = district {
            let d = dist.trim();
            if !d.is_empty() && d != "ALL" {
                communities.retain(|c| c.district.trim() == d);
            }
        }
        let total_n = communities.len();
        let run_id = self.db.start_sync_run(trigger_type, total_n)?;
        let log_path = self.paths.daily_log_path();

        let mut results: Vec<Value> = Vec::new();
        let mut succeeded = 0usize;
        let mut failed = 0usize;
        let date_str = snapshot_date
            .map(|s| s.to_string())
            .unwrap_or_else(today_str);

        let mut to_fetch: Vec<Community> = Vec::new();
        for comm in &communities {
            let cid = comm.id.unwrap_or(0);
            if !force {
                if let Some(existing) = self.db.get_snapshot(cid, &date_str)? {
                    if existing.status == "ok" {
                        succeeded += 1;
                        results.push(json!({
                            "community_id": cid,
                            "display_name": comm.display_name,
                            "snapshot_date": date_str,
                            "skipped": true,
                            "status": "ok",
                            "snapshot": existing,
                        }));
                        continue;
                    }
                }
            }
            to_fetch.push(comm.clone());
        }

        let groups = group_communities_for_streaming(&to_fetch);
        let group_total = groups.len();
        let skipped_n = total_n.saturating_sub(to_fetch.len());
        append_log(
            &log_path,
            "INFO",
            &format!(
                "=== Sync Run #{run_id} started (trigger={trigger_type}, force={force}, district={:?}, total={total_n}, skipped={skipped_n}, to_fetch={}, groups={group_total}) ===",
                district,
                to_fetch.len()
            ),
        );

        let global_cfg = self.load_source_config();
        let _ = self.db.update_sync_run_progress(run_id, succeeded, failed);
        if let Some(st_arc) = progress_state {
            let mut g = st_arc.lock().unwrap_or_else(|e| e.into_inner());
            g.saved_count = succeeded + failed;
            g.total_count = total_n;
        }

        if !groups.is_empty() {
            let mut five8_budget_used = 0usize;

            for (g_idx, group) in groups.iter().enumerate() {
                let group_label = if group.len() == 1 {
                    group[0].display_name.clone()
                } else {
                    format!("{} 等 {} 项", group[0].search_keyword, group.len())
                };
                let saved_before_group = succeeded + failed;

                let pool = self.sources.fetch_batch_separated_with_budget(
                    group,
                    &global_cfg,
                    &mut five8_budget_used,
                    |phase, p_prog, alerts| {
                        if let Some(st_arc) = progress_state {
                            let mut g = st_arc.lock().unwrap_or_else(|e| e.into_inner());
                            let header = format!(
                                "第 {}/{} 组（已入库 {}/{}）· {} · {}",
                                g_idx + 1,
                                group_total,
                                saved_before_group,
                                total_n,
                                group_label,
                                phase
                            );
                            g.phase = header.clone();
                            g.saved_count = saved_before_group;
                            g.total_count = total_n;
                            g.platform_progress = p_prog.clone();
                            g.source_alerts = alerts;
                            g.source_health = self.sources.telemetry.snapshot_summary_json();
                            g.message =
                                format_live_progress_message(&header, &group_label, &p_prog);
                        }
                    },
                );

                let fetched_at = now_iso();
                let mut group_failed = 0usize;
                for comm in group {
                    let cid = comm.id.unwrap_or(0);
                    match self.save_community_snapshot_from_pool(
                        comm,
                        &pool,
                        &global_cfg,
                        &date_str,
                        &fetched_at,
                    ) {
                        Ok(res) => {
                            let st = res
                                .get("status")
                                .and_then(|v| v.as_str())
                                .unwrap_or("failed");
                            if st == "ok" || st == "partial" {
                                succeeded += 1;
                            } else {
                                failed += 1;
                                group_failed += 1;
                            }
                            results.push(res);
                        }
                        Err(e) => {
                            failed += 1;
                            group_failed += 1;
                            append_log(
                                &log_path,
                                "ERROR",
                                &format!("Sync failed for #{cid} ({}): {e}", comm.display_name),
                            );
                            results.push(json!({
                                "community_id": cid,
                                "display_name": comm.display_name,
                                "snapshot_date": date_str,
                                "skipped": false,
                                "status": "failed",
                                "error": e.to_string(),
                            }));
                        }
                    }
                }

                self.persist_source_telemetry();
                let _ = self.db.update_sync_run_progress(run_id, succeeded, failed);
                if g_idx == 0
                    || (g_idx + 1) % 5 == 0
                    || g_idx + 1 == group_total
                    || group_failed > 0
                {
                    append_log(
                        &log_path,
                        if group_failed > 0 { "WARN" } else { "INFO" },
                        &format!(
                            "[Sync #{run_id}] progress: group {}/{group_total}, saved {}/{total_n} (ok={succeeded}, failed={failed}) · {group_label}",
                            g_idx + 1,
                            succeeded + failed,
                        ),
                    );
                }
                if let Some(st_arc) = progress_state {
                    let mut g = st_arc.lock().unwrap_or_else(|e| e.into_inner());
                    g.saved_count = succeeded + failed;
                    g.total_count = total_n;
                    g.source_health = self.sources.telemetry.snapshot_summary_json();
                    g.source_alerts = self.sources.telemetry.recent_alerts(12);
                    g.phase = format!(
                        "已实时入库 {}/{} 项（刚完成：{}）",
                        succeeded + failed,
                        total_n,
                        group_label
                    );
                }
            }
        }

        let run_status = if failed == 0 {
            "ok"
        } else if succeeded > 0 {
            "partial"
        } else {
            "failed"
        };

        let summary_rows: Vec<Value> = results
            .iter()
            .map(|r| {
                let snap = r.get("snapshot");
                json!({
                    "community_id": r.get("community_id"),
                    "display_name": r.get("display_name"),
                    "status": r.get("status"),
                    "skipped": r.get("skipped").and_then(|v| v.as_bool()).unwrap_or(false),
                    "preserved_existing": r.get("preserved_existing").and_then(|v| v.as_bool()).unwrap_or(false),
                    "annual_yield_pct": snap.and_then(|s| s.get("annual_yield_pct")).cloned().unwrap_or(Value::Null),
                    "net_annual_yield_pct": snap.and_then(|s| s.get("net_annual_yield_pct")).cloned().unwrap_or(Value::Null),
                    "sale_unit_median": snap.and_then(|s| s.get("sale_unit_median")).cloned().unwrap_or(Value::Null),
                    "rent_unit_median": snap.and_then(|s| s.get("rent_unit_median")).cloned().unwrap_or(Value::Null),
                    "error": r.get("warning").and_then(|v| v.as_str()).or_else(|| r.get("error").and_then(|v| v.as_str())).or_else(|| snap.and_then(|s| s.get("error_message")).and_then(|v| v.as_str())).unwrap_or(""),
                })
            })
            .collect();

        let source_health_snap = self.sources.telemetry.snapshot_summary_json();
        let summary = json!({
            "snapshot_date": date_str,
            "force": force,
            "source_health": source_health_snap,
            "results": summary_rows,
        });
        self.db
            .finish_sync_run(run_id, succeeded, failed, run_status, &summary)?;
        let _ = self.sync_market_price_history(false);
        if succeeded > 0 {
            let should_deliver = !matches!(trigger_type, "test");
            if let Err(e) = self.evaluate_and_record_briefing(trigger_type, should_deliver, false) {
                append_log(
                    &log_path,
                    "WARN",
                    &format!("[Briefing] Evaluation skipped due to error: {e}"),
                );
            }
        }
        for alert in self.sources.telemetry.recent_alerts(5) {
            if alert.level == "error" || alert.level == "warn" {
                append_log(
                    &log_path,
                    if alert.level == "error" { "WARN" } else { "INFO" },
                    &format!("[SourceAlert] {}", alert.message),
                );
            }
        }
        append_log(
            &log_path,
            "INFO",
            &format!(
                "=== Sync Run #{run_id} finished: status={run_status}, succeeded={succeeded}/{} ===",
                communities.len()
            ),
        );

        Ok(json!({
            "run_id": run_id,
            "status": run_status,
            "total": communities.len(),
            "succeeded": succeeded,
            "failed": failed,
            "source_health": source_health_snap,
            "results": results,
        }))
    }

    pub(crate) fn needs_today_sync(&self) -> Result<bool> {
        let today = today_str();
        for comm in self.db.list_communities(true)? {
            let cid = comm.id.unwrap_or(0);
            match self.db.get_snapshot(cid, &today)? {
                Some(s) if s.status != "failed" => {}
                _ => return Ok(true),
            }
        }
        Ok(false)
    }
}

fn format_live_progress_message(
    phase: &str,
    scope: &str,
    platforms: &[PlatformProgress],
) -> String {
    if platforms.is_empty() {
        return format!("{phase}（{scope}）");
    }
    let parts: Vec<String> = platforms
        .iter()
        .map(|p| {
            let st_tag = match p.state.as_str() {
                "circuit_open" => "熔断",
                "degraded" => "降级",
                "needs_cookie" => "需Cookie",
                "done" => "完成",
                _ => "",
            };
            if st_tag.is_empty() {
                format!("{} {}/{}", p.name, p.completed, p.total)
            } else {
                format!("{} {}/{}({})", p.name, p.completed, p.total, st_tag)
            }
        })
        .collect();
    format!("{phase} · {}", parts.join(" | "))
}

pub fn group_communities_for_streaming(communities: &[Community]) -> Vec<Vec<Community>> {
    let mut groups: Vec<Vec<Community>> = Vec::new();
    let mut key_to_idx: HashMap<(String, String), usize> = HashMap::new();
    for comm in communities {
        let key = (
            comm.city_code.trim().to_lowercase(),
            comm.search_keyword.trim().to_lowercase(),
        );
        if let Some(&idx) = key_to_idx.get(&key) {
            groups[idx].push(comm.clone());
        } else {
            let idx = groups.len();
            key_to_idx.insert(key, idx);
            groups.push(vec![comm.clone()]);
        }
    }
    groups
}

#[derive(Debug, Clone, Default, Serialize)]
pub(crate) struct SyncState {
    running: bool,
    external: bool,
    latest_run_id: Option<i64>,
    latest_run_status: String,
    phase: String,
    message: String,
    saved_count: usize,
    total_count: usize,
    platform_progress: Vec<PlatformProgress>,
    source_alerts: Vec<SourceAlert>,
    source_health: Value,
    last_error: String,
    last_result: Option<Value>,
}

struct SyncRunningGuard {
    state: Arc<Mutex<SyncState>>,
    service: Arc<HomeViewerService>,
    completed: bool,
}

impl Drop for SyncRunningGuard {
    fn drop(&mut self) {
        if !self.completed {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.running {
                guard.running = false;
                if guard.last_error.is_empty() {
                    guard.last_error = "后台同步线程异常中断".to_string();
                }
                guard.phase.clear();
                guard.message.clear();
                guard.source_health = self.service.sources.telemetry.snapshot_summary_json();
                guard.source_alerts = self.service.sources.telemetry.recent_alerts(10);
            }
        }
    }
}

pub struct SyncCoordinator {
    service: Arc<HomeViewerService>,
    state: Arc<Mutex<SyncState>>,
}

impl SyncCoordinator {
    pub(crate) fn new(service: Arc<HomeViewerService>) -> Self {
        Self {
            service,
            state: Arc::new(Mutex::new(SyncState::default())),
        }
    }

    pub(crate) fn start_async(
        &self,
        community_id: Option<i64>,
        force: bool,
        trigger_type: &str,
    ) -> bool {
        self.start_async_filtered(community_id, None, None, force, trigger_type)
    }

    pub(crate) fn start_async_filtered(
        &self,
        community_id: Option<i64>,
        district: Option<String>,
        community_ids: Option<Vec<i64>>,
        force: bool,
        trigger_type: &str,
    ) -> bool {
        if community_id.is_none()
            && self
                .service
                .db
                .get_active_external_sync_run(Some(std::process::id()), 600)
                .ok()
                .flatten()
                .is_some()
        {
            return false;
        }
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.running {
                return false;
            }
            guard.running = true;
            guard.external = false;
            guard.last_error.clear();
            guard.saved_count = 0;
            guard.total_count = 0;
            guard.platform_progress.clear();
            guard.phase = "正在规划分平台采集任务…".to_string();
            guard.message = if let Some(cid) = community_id {
                format!("正在分平台采集小区 #{cid}...")
            } else if let Some(ref ids) = community_ids {
                format!("正在分平台采集新加入的 {} 个小区...", ids.len())
            } else if let Some(ref dist) = district {
                format!("正在分平台采集 {dist} 全部启用小区...")
            } else {
                "正在分平台采集全部启用小区...".to_string()
            };
        }

        let svc = Arc::clone(&self.service);
        let st = Arc::clone(&self.state);
        let trig = trigger_type.to_string();

        thread::spawn(move || {
            let mut run_guard = SyncRunningGuard {
                state: Arc::clone(&st),
                service: Arc::clone(&svc),
                completed: false,
            };
            let res = if let Some(cid) = community_id {
                svc.sync_community_with_progress(cid, force, None, Some(&st))
            } else {
                svc.sync_subset_with_progress(
                    community_ids,
                    district.as_deref(),
                    force,
                    &trig,
                    None,
                    Some(&st),
                )
            };
            let mut guard = st.lock().unwrap_or_else(|e| e.into_inner());
            match res {
                Ok(v) => guard.last_result = Some(v),
                Err(e) => guard.last_error = e.to_string(),
            }
            guard.source_health = svc.sources.telemetry.snapshot_summary_json();
            guard.source_alerts = svc.sources.telemetry.recent_alerts(10);
            guard.running = false;
            guard.phase.clear();
            guard.message.clear();
            run_guard.completed = true;
        });
        true
    }

    pub(crate) fn status(&self) -> SyncState {
        let mut snap = self.state.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Ok(Some(latest)) = self.service.db.get_latest_sync_run() {
            snap.latest_run_id = Some(latest.id);
            snap.latest_run_status = latest.status;
        }
        if !snap.running {
            self.service.refresh_telemetry_if_newer_in_db();
            if let Ok(Some(ext)) = self
                .service
                .db
                .get_active_external_sync_run(Some(std::process::id()), 600)
            {
                let saved = (ext.succeeded + ext.failed).max(0) as usize;
                let total = ext.total_communities.max(0) as usize;
                let label = match ext.trigger_type.as_str() {
                    "scheduled" => "后台定时采集",
                    "cli" => "命令行采集",
                    _ => "后台进程采集",
                };
                snap.running = true;
                snap.external = true;
                snap.saved_count = saved;
                snap.total_count = total;
                snap.phase = format!(
                    "{label}进行中（Run #{}）· 已完成 {saved}/{total}（成功 {} / 失败 {}）",
                    ext.id, ext.succeeded, ext.failed
                );
                snap.message = snap.phase.clone();
            }
        }
        snap.source_health = self.service.sources.telemetry.snapshot_summary_json();
        snap.source_alerts = self.service.sources.telemetry.recent_alerts(10);
        snap
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppPaths;
    use crate::db::Database;

    #[test]
    fn coordinator_status_surfaces_active_external_scheduled_sync() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths {
            root_dir: dir.path().to_path_buf(),
            data_dir: dir.path().join("data"),
            db_path: dir.path().join("data").join("test.db"),
            log_dir: dir.path().join("logs"),
            frontend_dir: dir.path().join("frontend"),
            exe_path: dir.path().join("test.exe"),
        };
        let db = Database::open(&paths.db_path).unwrap();
        let conn = rusqlite::Connection::open(&paths.db_path).unwrap();
        let fresh_hb = now_iso();
        conn.execute(
            "INSERT INTO sync_runs (started_at, trigger_type, total_communities, succeeded, failed, status, summary_json) VALUES (?1, 'scheduled', 103, 56, 1, 'running', ?2)",
            rusqlite::params![
                fresh_hb,
                json!({"pid": 999_999_999u64, "heartbeat_at": fresh_hb}).to_string()
            ],
        )
        .unwrap();
        drop(conn);

        let svc = Arc::new(HomeViewerService::from_db(db, paths));
        let coord = SyncCoordinator::new(Arc::clone(&svc));
        let st = coord.status();
        assert!(st.running);
        assert!(st.external);
        assert_eq!(st.saved_count, 57);
        assert_eq!(st.total_count, 103);
        assert!(st.phase.contains("后台定时采集进行中"));
        assert!(st.phase.contains("57/103"));
        assert_eq!(st.latest_run_id, Some(1));
        assert!(!coord.start_async(None, true, "desktop"));

        svc.db
            .finish_sync_run(1, 102, 1, "partial", &json!({"ok": 102}))
            .unwrap();
        let after = coord.status();
        assert!(!after.running);
        assert!(!after.external);
        assert_eq!(after.latest_run_id, Some(1));
        assert_eq!(after.latest_run_status, "partial");
    }
}
