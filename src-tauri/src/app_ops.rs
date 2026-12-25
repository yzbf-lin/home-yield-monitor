use crate::config::AppPaths;
use crate::db::SyncRecoveryPolicy;
use crate::geo::{
    clear_tile_cache, fetch_or_cache_map_tile, geocode_single_community, get_tile_cache_stats,
    resolve_city_boundary, GeocodeCoordinator, MapTileResponse,
};
use crate::scheduler::{get_windows_task_status, read_recent_logs};
use crate::service::{
    parse_batch_add_items, AddCommunityInput, HomeViewerService, SyncCoordinator,
};
use crate::update::UpdateManager;
use anyhow::Result;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub(crate) enum OpError {
    NotFound(String),
    Internal(String),
}

impl OpError {
    pub(crate) fn status_code(&self) -> u16 {
        match self {
            Self::NotFound(_) => 404,
            Self::Internal(_) => 500,
        }
    }

    pub(crate) fn into_message(self) -> String {
        match self {
            Self::NotFound(msg) | Self::Internal(msg) => msg,
        }
    }
}

pub(crate) struct ExportPayload {
    pub(crate) filename: &'static str,
    pub(crate) content_type: &'static str,
    pub(crate) content: String,
}

impl ExportPayload {
    pub(crate) fn into_json(self) -> Value {
        json!({ "filename": self.filename, "content": self.content })
    }
}

#[derive(Clone)]
pub(crate) struct AppRuntime {
    pub(crate) service: Arc<HomeViewerService>,
    pub(crate) coordinator: Arc<SyncCoordinator>,
    pub(crate) geocoder: Arc<GeocodeCoordinator>,
    pub(crate) updater: Arc<UpdateManager>,
    pub(crate) paths: AppPaths,
    pub(crate) close_to_tray: Arc<AtomicBool>,
    pub(crate) allow_exit: Arc<AtomicBool>,
}

impl AppRuntime {
    pub(crate) fn from_service(service: Arc<HomeViewerService>) -> Result<Self> {
        service.ensure_default_watchlist()?;
        if let Ok(recovered) =
            service.recover_stale_sync_runs(SyncRecoveryPolicy::InterruptInteractiveAndStale)
        {
            if !recovered.is_empty() {
                println!(
                    "[home-viewer] Recovered {} interrupted sync run(s): {:?}",
                    recovered.len(),
                    recovered
                );
            }
        }
        let paths = service.paths.clone();
        let initial_close_to_tray = service.load_desktop_behavior().close_to_tray;
        let coordinator = Arc::new(SyncCoordinator::new(Arc::clone(&service)));
        let geocoder = Arc::new(GeocodeCoordinator::new(Arc::clone(&service)));
        let updater = UpdateManager::new(paths.clone());
        Ok(Self {
            service,
            coordinator,
            geocoder,
            updater,
            paths,
            close_to_tray: Arc::new(AtomicBool::new(initial_close_to_tray)),
            allow_exit: Arc::new(AtomicBool::new(false)),
        })
    }

    pub(crate) fn bootstrap(paths: AppPaths, mode_banner: &str) -> Result<Self> {
        let service = Arc::new(HomeViewerService::new(paths)?);
        let runtime = Self::from_service(service)?;
        runtime.log_startup_banner(mode_banner, None);
        Ok(runtime)
    }

    pub(crate) fn log_startup_banner(&self, mode_banner: &str, watchlist_suffix: Option<&str>) {
        let comm_count = self
            .service
            .db
            .list_communities(false)
            .map(|v| v.len())
            .unwrap_or(0);
        println!("[home-viewer] {mode_banner}");
        println!("[home-viewer] Database: {}", self.paths.db_path.display());
        match watchlist_suffix {
            Some(suffix) => {
                println!("[home-viewer] Watchlist: {comm_count} communities ({suffix})")
            }
            None => println!("[home-viewer] Watchlist: {comm_count} communities"),
        }
        let _ = std::io::Write::flush(&mut std::io::stdout());
    }

    pub(crate) fn overview_payload(&self, days: i64) -> Result<Value, String> {
        let mut data = self.service.get_overview(days).map_err(|e| e.to_string())?;
        if let Some(obj) = data.as_object_mut() {
            obj.insert("sync_state".into(), json!(self.coordinator.status()));
            obj.insert("geocode_state".into(), json!(self.geocoder.status()));
            obj.insert("schedule".into(), get_windows_task_status(&self.paths));
            obj.insert("desktop_behavior".into(), self.desktop_behavior_payload());
        }
        Ok(data)
    }

    pub(crate) fn desktop_behavior_payload(&self) -> Value {
        json!({
            "close_to_tray": self.close_to_tray.load(Ordering::Relaxed),
        })
    }

    pub(crate) fn update_desktop_behavior_payload(&self, payload: &Value) -> Result<Value, String> {
        let cfg = self
            .service
            .update_desktop_behavior(payload)
            .map_err(|e| e.to_string())?;
        self.close_to_tray
            .store(cfg.close_to_tray, Ordering::Relaxed);
        Ok(json!(cfg))
    }

    pub(crate) fn community_history_payload(
        &self,
        community_id: i64,
        days: i64,
    ) -> Result<Value, OpError> {
        let Some(comm) = self
            .service
            .db
            .get_community(community_id)
            .map_err(|e| OpError::Internal(e.to_string()))?
        else {
            return Err(OpError::NotFound("小区不存在".to_string()));
        };
        let history = self
            .service
            .db
            .get_snapshots_history(community_id, days)
            .map_err(|e| OpError::Internal(e.to_string()))?;
        Ok(json!({ "community": comm, "history": history }))
    }

    pub(crate) fn community_listings_payload(
        &self,
        community_id: i64,
        date: Option<&str>,
        listing_type: Option<&str>,
        include_excluded: bool,
    ) -> Result<Value, String> {
        let rows = self
            .service
            .db
            .get_listings_for_snapshot(community_id, date, listing_type, include_excluded)
            .map_err(|e| e.to_string())?;
        Ok(json!({
            "community_id": community_id,
            "count": rows.len(),
            "listings": rows,
        }))
    }

    pub(crate) fn add_community_and_sync(
        &self,
        payload: &Value,
        trigger: &str,
    ) -> Result<Value, String> {
        let input = AddCommunityInput::from_json(payload);
        let want_sync = payload
            .get("sync_now")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let mut res = self
            .service
            .add_community(input)
            .map_err(|e| e.to_string())?;
        if want_sync {
            if let Some(cid) = res
                .get("community")
                .and_then(|c| c.get("id"))
                .and_then(|v| v.as_i64())
            {
                let started = self.coordinator.start_async(Some(cid), true, trigger);
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("sync_started".into(), json!(started));
                }
            }
        }
        Ok(res)
    }

    pub(crate) fn batch_add_and_sync(
        &self,
        payload: &Value,
        trigger: &str,
    ) -> Result<Value, String> {
        let city = payload.get("city").and_then(|v| v.as_str()).unwrap_or("福州");
        let default_district = payload
            .get("district")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let default_segment = payload
            .get("property_segment")
            .and_then(|v| v.as_str())
            .unwrap_or("all");
        let want_sync = payload
            .get("sync_now")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let items = parse_batch_add_items(payload);
        let mut res = self
            .service
            .batch_add_communities(city, default_district, items, default_segment)
            .map_err(|e| e.to_string())?;
        if want_sync {
            let added_ids: Vec<i64> = res
                .get("added_ids")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|x| x.as_i64()).collect())
                .unwrap_or_default();
            if !added_ids.is_empty() {
                let started = self.coordinator.start_async_filtered(
                    None,
                    None,
                    Some(added_ids),
                    false,
                    trigger,
                );
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("sync_started".into(), json!(started));
                    obj.insert("sync_state".into(), json!(self.coordinator.status()));
                }
            }
        }
        Ok(res)
    }

    pub(crate) fn delete_community_payload(&self, community_id: i64) -> Result<Value, OpError> {
        let deleted = self
            .service
            .db
            .delete_community(community_id)
            .map_err(|e| OpError::Internal(e.to_string()))?;
        if !deleted {
            return Err(OpError::NotFound("小区不存在".to_string()));
        }
        Ok(json!({ "deleted": true, "id": community_id }))
    }

    pub(crate) fn schedule_status_payload(&self) -> Value {
        let mut st = get_windows_task_status(&self.paths);
        if let Some(obj) = st.as_object_mut() {
            obj.insert("recent_logs".into(), json!(read_recent_logs(&self.paths, 60)));
        }
        st
    }

    pub(crate) fn export_payload(
        &self,
        format: &str,
        community_id: Option<i64>,
        days: i64,
    ) -> Result<ExportPayload, String> {
        let content = self
            .service
            .export_data(format, community_id, days)
            .map_err(|e| e.to_string())?;
        let (filename, content_type) = if format.eq_ignore_ascii_case("json") {
            ("home_viewer_export.json", "application/json; charset=utf-8")
        } else {
            ("home_viewer_export.csv", "text/csv; charset=utf-8")
        };
        Ok(ExportPayload {
            filename,
            content_type,
            content,
        })
    }

    pub(crate) fn verify_beike_access_payload(
        &self,
        target: &str,
        city: &str,
        keyword: &str,
    ) -> Value {
        self.service.verify_beike_access(target, city, keyword)
    }

    pub(crate) fn market_insights_payload(&self) -> Result<Value, String> {
        self.service
            .get_market_insights()
            .map_err(|e| e.to_string())
    }

    pub(crate) fn community_insights_payload(&self, community_id: i64) -> Result<Value, OpError> {
        self.service
            .get_community_insights(community_id)
            .map_err(|e| {
                let msg = e.to_string();
                if msg == "小区不存在" {
                    OpError::NotFound(msg)
                } else {
                    OpError::Internal(msg)
                }
            })
    }

    pub(crate) fn alert_config_payload(&self) -> Value {
        json!({
            "alert_config": self.service.load_alert_config(),
            "leverage_defaults": self.service.load_leverage_params(),
        })
    }

    pub(crate) fn update_alert_config_payload(&self, payload: &Value) -> Result<Value, String> {
        let alert_config = self
            .service
            .update_alert_config(payload)
            .map_err(|e| e.to_string())?;
        let leverage_defaults = if let Some(lev) = payload.get("leverage_defaults") {
            self.service
                .update_leverage_params(lev)
                .map_err(|e| e.to_string())?
        } else {
            self.service.load_leverage_params()
        };
        Ok(json!({
            "alert_config": alert_config,
            "leverage_defaults": leverage_defaults,
        }))
    }

    pub(crate) fn test_alert_delivery_payload(&self) -> Result<Value, String> {
        let (briefing, delivery) = self
            .service
            .evaluate_and_record_briefing("manual_test", true, true)
            .map_err(|e| e.to_string())?;
        Ok(json!({
            "briefing": briefing,
            "delivery": delivery,
        }))
    }

    pub(crate) fn city_map_boundary_payload(&self, city: &str) -> Result<Value, String> {
        resolve_city_boundary(&self.service, city).map_err(|e| e.to_string())
    }

    pub(crate) fn geocode_community_payload(
        &self,
        community_id: i64,
        force: bool,
    ) -> Result<Value, OpError> {
        geocode_single_community(&self.service, community_id, force).map_err(|e| {
            let msg = e.to_string();
            if msg == "小区不存在" {
                OpError::NotFound(msg)
            } else {
                OpError::Internal(msg)
            }
        })
    }

    pub(crate) fn start_geocode_batch_payload(
        &self,
        city: Option<String>,
        force: bool,
    ) -> Value {
        let started = self.geocoder.start_batch(city, force);
        json!({
            "started": started,
            "geocode_state": self.geocoder.status(),
        })
    }

    pub(crate) fn map_tile_payload(
        &self,
        layer: &str,
        z: u8,
        x: u32,
        y: u32,
    ) -> Result<MapTileResponse, String> {
        fetch_or_cache_map_tile(&self.paths, layer, z, x, y).map_err(|e| e.to_string())
    }

    pub(crate) fn map_tile_cache_stats_payload(&self) -> Value {
        get_tile_cache_stats(&self.paths)
    }

    pub(crate) fn clear_map_tile_cache_payload(&self) -> Result<Value, String> {
        clear_tile_cache(&self.paths).map_err(|e| e.to_string())
    }

    pub(crate) fn install_update_and_schedule_exit<F>(&self, on_exit: F) -> Result<Value, String>
    where
        F: FnOnce() + Send + 'static,
    {
        let status = self.updater.install().map_err(|e| e.to_string())?;
        let need_exit = status.restart_required;
        let payload = json!(status);
        if need_exit {
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(350));
                on_exit();
            });
        }
        Ok(payload)
    }
}
