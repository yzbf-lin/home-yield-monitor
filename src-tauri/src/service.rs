mod input;
mod insights;
mod sync;

pub use input::BatchAddItem;
pub(crate) use input::{parse_batch_add_items, AddCommunityInput};
pub use sync::{group_communities_for_streaming, SyncCoordinator};

use crate::analytics::{
    compute_deltas, compute_net_yield, mean_of, median_of, round_digits,
};
use crate::beike::session::validate_beike_cookie_header;
use crate::cities::resolve_city;
use crate::config::{append_log, today_str, AppPaths};
use crate::db::{Database, SyncRecoveryPolicy};
use crate::http_client::PoliteHttpClient;
use crate::models::{default_cost_params, Community};
use crate::sources::{supports_cookie, HealthState, SourceConfig, SourceManager};
use anyhow::{anyhow, Result};
use input::{infer_search_keyword, CommunityPatch};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

const SETTING_DATA_SOURCE_CONFIG: &str = "data_source_config";
const SETTING_SOURCE_TELEMETRY: &str = "source_health_telemetry";
const SETTING_SOURCE_COOKIES: &str = "source_cookies";
const SETTING_DESKTOP_BEHAVIOR: &str = "desktop_behavior";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopBehaviorConfig {
    #[serde(default)]
    pub close_to_tray: bool,
}

pub struct HomeViewerService {
    pub(crate) paths: AppPaths,
    pub db: Database,
    pub sources: SourceManager,
    beike_cookie_config_error: Mutex<Option<&'static str>>,
}

impl HomeViewerService {
    pub fn new(paths: AppPaths) -> Result<Self> {
        let db = Database::open(&paths.db_path)?;
        Ok(Self::from_db(db, paths))
    }

    pub fn from_db(db: Database, paths: AppPaths) -> Self {
        let http = Arc::new(PoliteHttpClient::new());
        let sources = SourceManager::new(http);
        let svc = Self { paths, db, sources, beike_cookie_config_error: Mutex::new(None) };
        svc.load_persisted_telemetry();
        svc.load_persisted_cookies();
        svc
    }

    pub fn load_desktop_behavior(&self) -> DesktopBehaviorConfig {
        match self.db.get_setting(SETTING_DESKTOP_BEHAVIOR) {
            Ok(Some(raw)) => serde_json::from_str::<DesktopBehaviorConfig>(&raw).unwrap_or_default(),
            _ => DesktopBehaviorConfig::default(),
        }
    }

    pub fn update_desktop_behavior(&self, payload: &Value) -> Result<DesktopBehaviorConfig> {
        let mut cfg = self.load_desktop_behavior();
        if let Some(v) = payload.get("close_to_tray").and_then(Value::as_bool) {
            cfg.close_to_tray = v;
        }
        self.db
            .set_setting(SETTING_DESKTOP_BEHAVIOR, &serde_json::to_string(&cfg)?)?;
        Ok(cfg)
    }

    fn load_persisted_cookies(&self) {
        if let Ok(Some(raw)) = self.db.get_setting(SETTING_SOURCE_COOKIES) {
            if let Ok(mut map) = serde_json::from_str::<HashMap<String, String>>(&raw) {
                if let Some(header) = map.get_mut("beike") {
                    let validated = validate_beike_cookie_header(header);
                    *self.beike_cookie_config_error.lock().unwrap_or_else(|e| e.into_inner()) =
                        validated.as_ref().err().copied();
                    *header = validated.unwrap_or_default();
                }
                self.sources.load_platform_cookies(&map);
            }
        }
    }

    fn load_persisted_telemetry(&self) {
        if let Ok(Some(raw)) = self.db.get_setting(SETTING_SOURCE_TELEMETRY) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                self.restore_source_telemetry(val);
            }
        }
    }

    fn restore_source_telemetry(&self, mut val: Value) {
        let entry = &val["entries"]["beike"];
        if entry.get("verification_page").is_none()
            && matches!(
                entry["state"].as_str().map(HealthState::from_str_lossy),
                Some(HealthState::CircuitOpen | HealthState::HalfOpen)
            )
        {
            if let (Some(at), Some(prefix)) = (
                entry["last_error_at"].as_str(),
                entry["last_error"].as_str().and_then(|s| s.strip_suffix('…')),
            ) {
                if entry["last_ok_at"].as_str().unwrap_or("") < at
                    && crate::beike::session::is_legacy_beike_captcha(prefix)
                {
                    if let Ok(metas) = self.db.snapshot_source_metas_at(at) {
                        if let Some(page) =
                            crate::beike::session::recover_legacy_verification_page_from_metas(
                                &metas, prefix,
                            )
                        {
                            val["entries"]["beike"]["verification_page"] = json!(page);
                        }
                    }
                }
            }
        }
        self.sources.telemetry.load_json(&val);
    }

    pub fn recover_stale_sync_runs(&self, policy: SyncRecoveryPolicy) -> Result<Vec<i64>> {
        let recovered = self.db.recover_interrupted_sync_runs(policy, 30)?;
        if !recovered.is_empty() {
            let id_list = recovered
                .iter()
                .map(|id| format!("#{id}"))
                .collect::<Vec<_>>()
                .join(", ");
            append_log(
                &self.paths.daily_log_path(),
                "WARN",
                &format!(
                    "Recovered {} interrupted sync run(s) from previous session: {id_list} (marked as interrupted)",
                    recovered.len()
                ),
            );
        }
        Ok(recovered)
    }

    fn refresh_telemetry_if_newer_in_db(&self) {
        let Ok(Some(raw)) = self.db.get_setting(SETTING_SOURCE_TELEMETRY) else {
            return;
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        let db_ts = val.get("updated_at").and_then(|v| v.as_str()).unwrap_or("");
        let mem_snap = self.sources.telemetry.snapshot_summary_json();
        let mem_ts = mem_snap
            .get("updated_at")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if !db_ts.is_empty() && db_ts > mem_ts {
            self.restore_source_telemetry(val);
        }
    }

    pub fn persist_source_telemetry(&self) {
        let payload = self.sources.telemetry.export_json();
        if let Ok(serialized) = serde_json::to_string(&payload) {
            let _ = self.db.set_setting(SETTING_SOURCE_TELEMETRY, &serialized);
        }
    }

    pub fn load_source_config(&self) -> SourceConfig {
        match self.db.get_setting(SETTING_DATA_SOURCE_CONFIG) {
            Ok(Some(raw)) => serde_json::from_str::<SourceConfig>(&raw)
                .unwrap_or_default()
                .normalized(),
            _ => SourceConfig::default(),
        }
    }

    pub(crate) fn get_source_config_status(&self) -> Value {
        self.refresh_telemetry_if_newer_in_db();
        let cfg = self.load_source_config();
        let mut catalog = self.sources.catalog(&cfg);
        let cookie_error = *self.beike_cookie_config_error.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(message) = cookie_error {
            if let Some(entry) = catalog.iter_mut().find(|entry| entry["id"] == "beike") {
                entry["cookie_config_error"] = json!(message);
            }
        }
        let telemetry = self.sources.telemetry.snapshot_summary_json();
        let alerts = self.sources.telemetry.recent_alerts(15);
        json!({
            "config": cfg,
            "sources": catalog,
            "telemetry": telemetry,
            "alerts": alerts,
        })
    }

    pub fn update_source_config(&self, payload: &Value) -> Result<Value> {
        let mut cfg = self.load_source_config();
        if let Some(s) = payload.get("strategy").and_then(|v| v.as_str()) {
            cfg.strategy = s.trim().to_string();
        }
        if let Some(arr) = payload.get("priority").and_then(|v| v.as_array()) {
            cfg.priority = arr
                .iter()
                .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                .collect();
        }
        if let Some(arr) = payload.get("enabled_sources").and_then(|v| v.as_array()) {
            cfg.enabled_sources = arr
                .iter()
                .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                .collect();
        }
        if let Some(n) = payload
            .get("min_samples_before_fallback")
            .and_then(|v| v.as_u64())
        {
            cfg.min_samples_before_fallback = n as usize;
        }
        let reset_breakers = payload
            .get("reset_breakers")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let clear_stats = payload
            .get("clear_stats")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if reset_breakers || clear_stats {
            self.sources.reset_all_breakers(clear_stats);
            self.persist_source_telemetry();
        }
        let cfg = cfg.normalized();
        self.db
            .set_setting(SETTING_DATA_SOURCE_CONFIG, &serde_json::to_string(&cfg)?)?;
        Ok(self.get_source_config_status())
    }

    pub fn update_source_cookie(&self, payload: &Value) -> Result<Value> {
        let sid = payload
            .get("source_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_lowercase();
        if !supports_cookie(&sid) {
            return Err(anyhow!(
                "不支持为数据源 '{sid}' 配置 Cookie（支持：beike / anjuke / wuba / xingfuli / fang）"
            ));
        }

        let raw_cookie = payload
            .get("cookie")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let clean = if sid == "beike" {
            validate_beike_cookie_header(raw_cookie)
                .map_err(|msg| anyhow!("{msg}"))?
        } else {
            let mut s = raw_cookie.replace(['\r', '\n'], "").trim().to_string();
            if s.get(..7)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("cookie:"))
            {
                s = s[7..].trim().to_string();
            }
            s
        };

        let mut map: HashMap<String, String> = self
            .db
            .get_setting(SETTING_SOURCE_COOKIES)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<HashMap<String, String>>(&raw).ok())
            .unwrap_or_default();

        let session_changed = if sid == "beike" {
            self.refresh_telemetry_if_newer_in_db();
            let previous = map.get(&sid).map(String::as_str).unwrap_or_default();
            let previous = validate_beike_cookie_header(previous);
            let legacy_guest = self.beike_cookie_config_error.lock().unwrap_or_else(|e| e.into_inner()).is_some();
            if !legacy_guest && previous.as_deref() == Ok(clean.as_str()) {
                return Ok(self.get_source_config_status());
            }
            let active = if legacy_guest { "" } else { previous.as_deref().unwrap_or_default() };
            active != clean
        } else {
            true
        };
        if clean.is_empty() {
            map.remove(&sid);
        } else {
            map.insert(sid.clone(), clean.clone());
        }
        self.db
            .set_setting(SETTING_SOURCE_COOKIES, &serde_json::to_string(&map)?)?;

        if sid == "beike" {
            *self.beike_cookie_config_error.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
        if !session_changed {
            // The ignored legacy header has been removed; the active session was already a guest.
            return Ok(self.get_source_config_status());
        }
        self.sources.set_platform_cookie(&sid, &clean);
        if sid == "beike" {
            self.sources.beike_login_setting_changed();
        } else {
            self.sources.reset_collector_breaker(&sid);
            self.sources.telemetry.reset_source_state(&sid);
        }
        self.persist_source_telemetry();

        Ok(self.get_source_config_status())
    }

    pub(crate) fn test_source_cookie(
        &self,
        source_id: &str,
        city_query: &str,
        keyword: &str,
    ) -> Result<Value> {
        let source_id = source_id.trim();
        let beike_session = if source_id == "beike" {
            self.refresh_telemetry_if_newer_in_db();
            Some(self.beike_session_mode())
        } else {
            None
        };
        let mut res = self
            .sources
            .test_cookie(source_id, city_query, keyword)
            .map_err(|e| anyhow!("{e}"))?;
        if let Some(session) = beike_session {
            res["session_mode"] = json!(session);
        }
        if res.get("attempted").and_then(Value::as_bool) != Some(false) {
            self.persist_source_telemetry();
        }
        if let Some(obj) = res.as_object_mut() {
            obj.insert("source_status".into(), self.get_source_config_status());
        }
        Ok(res)
    }

    fn beike_session_mode(&self) -> &'static str {
        self.sources.beike_session_mode()
    }

    pub(crate) fn verify_beike_access(&self, target: &str, city: &str, keyword: &str) -> Value {
        self.refresh_telemetry_if_newer_in_db();
        let session = self.beike_session_mode();
        let mut result = self.sources.verify_beike_access(target, city, keyword);
        if result["attempted"] == true {
            self.persist_source_telemetry();
        }
        result["session_mode"] = json!(session);
        result["source_status"] = self.get_source_config_status();
        result
    }

    pub fn probe_sources(&self, city_query: &str, keyword: &str) -> Result<Value> {
        let res = self
            .sources
            .probe_all(city_query, keyword)
            .map_err(|e| anyhow!("{e}"))?;
        self.persist_source_telemetry();
        Ok(res)
    }

    pub(crate) fn ensure_default_watchlist(&self) -> Result<Vec<Community>> {
        let existing = self.db.list_communities(false)?;
        if !existing.is_empty() {
            return Ok(existing);
        }

        let apt = default_cost_params("apartment");
        let res = default_cost_params("residential");

        let defaults = vec![
            Community {
                id: None,
                display_name: "中海寰宇公寓 · 1室单层 (≤65㎡)".to_string(),
                province: "福建".to_string(),
                city: "福州".to_string(),
                city_code: "fz".to_string(),
                district: "高新区".to_string(),
                search_keyword: "中海寰宇".to_string(),
                fang_newcode: "2212151916".to_string(),
                source_preference: String::new(),
                match_keywords: vec!["中海寰宇天下".to_string()],
                exclude_keywords: vec![],
                property_segment: "apartment".to_string(),
                min_area: Some(15.0),
                max_area: Some(65.0),
                room_counts: vec![1],
                title_include_keywords: vec![],
                title_exclude_keywords: vec![],
                dedup_similar: true,
                sale_discount_pct: apt.sale_discount_pct,
                vacancy_months: apt.vacancy_months,
                annual_holding_cost_sqm: apt.annual_holding_cost_sqm,
                tx_cost_pct: apt.tx_cost_pct,
                enabled: true,
                notes: "福建省福州市高新区中海寰宇天下 SOHO 单身公寓 / 1室单层出租口径（≤65㎡，1室）".to_string(),
                latitude: None,
                longitude: None,
                geo_source: String::new(),
                geo_address: String::new(),
                geo_bizcircle: String::new(),
                geo_updated_at: String::new(),
                created_at: String::new(),
                updated_at: String::new(),
            },
            Community {
                id: None,
                display_name: "中海寰宇公寓 · 2室复式LOFT (≤65㎡)".to_string(),
                province: "福建".to_string(),
                city: "福州".to_string(),
                city_code: "fz".to_string(),
                district: "高新区".to_string(),
                search_keyword: "中海寰宇".to_string(),
                fang_newcode: "2212151916".to_string(),
                source_preference: String::new(),
                match_keywords: vec!["中海寰宇天下".to_string()],
                exclude_keywords: vec![],
                property_segment: "apartment".to_string(),
                min_area: Some(15.0),
                max_area: Some(65.0),
                room_counts: vec![2],
                title_include_keywords: vec![],
                title_exclude_keywords: vec![],
                dedup_similar: true,
                sale_discount_pct: apt.sale_discount_pct,
                vacancy_months: apt.vacancy_months,
                annual_holding_cost_sqm: apt.annual_holding_cost_sqm,
                tx_cost_pct: apt.tx_cost_pct,
                enabled: true,
                notes: "中海寰宇天下 5米挑高复式 LOFT 两房整租口径（≤65㎡，2室），与1室单层分开测算避免混算失真".to_string(),
                latitude: None,
                longitude: None,
                geo_source: String::new(),
                geo_address: String::new(),
                geo_bizcircle: String::new(),
                geo_updated_at: String::new(),
                created_at: String::new(),
                updated_at: String::new(),
            },
            Community {
                id: None,
                display_name: "中海寰宇天下 · 普通住宅 (66-165㎡)".to_string(),
                province: "福建".to_string(),
                city: "福州".to_string(),
                city_code: "fz".to_string(),
                district: "高新区".to_string(),
                search_keyword: "中海寰宇".to_string(),
                fang_newcode: "2212151916".to_string(),
                source_preference: String::new(),
                match_keywords: vec!["中海寰宇天下".to_string()],
                exclude_keywords: vec![],
                property_segment: "residential".to_string(),
                min_area: Some(66.0),
                max_area: Some(165.0),
                room_counts: vec![],
                title_include_keywords: vec![],
                title_exclude_keywords: vec![],
                dedup_similar: true,
                sale_discount_pct: res.sale_discount_pct,
                vacancy_months: res.vacancy_months,
                annual_holding_cost_sqm: res.annual_holding_cost_sqm,
                tx_cost_pct: res.tx_cost_pct,
                enabled: true,
                notes: "同小区70年普通住宅板块对照（66-165㎡两至四房），便于对比公寓与住宅租售比差异".to_string(),
                latitude: None,
                longitude: None,
                geo_source: String::new(),
                geo_address: String::new(),
                geo_bizcircle: String::new(),
                geo_updated_at: String::new(),
                created_at: String::new(),
                updated_at: String::new(),
            },
        ];

        let mut created = Vec::new();
        for c in defaults {
            created.push(self.db.create_community(c)?);
        }
        Ok(created)
    }

    pub(crate) fn search_communities(
        &self,
        city_query: &str,
        keyword: &str,
        source_filter: Option<&str>,
    ) -> Result<Value> {
        let city_info = resolve_city(city_query).ok_or_else(|| {
            anyhow!("无法识别城市 '{city_query}'，请输入常见中文城市名（如：福州、厦门、北京、上海）")
        })?;
        let kw = keyword.trim();
        if kw.is_empty() {
            return Err(anyhow!("请输入小区关键词"));
        }

        let cfg = self.load_source_config();
        let (mut candidates, sources_queried) =
            self.sources
                .search_communities(&city_info, kw, source_filter, &cfg);
        self.persist_source_telemetry();
        candidates.truncate(18);
        let lj_info = self
            .sources
            .fetch_lianjia_supply_info(Some(&city_info), &infer_search_keyword(kw));

        let suggested = candidates
            .first()
            .and_then(|c| c.get("matched_query").and_then(|v| v.as_str()))
            .map(|s| s.to_string())
            .unwrap_or_else(|| infer_search_keyword(kw));

        Ok(json!({
            "city": city_info,
            "keyword": kw,
            "sources_queried": sources_queried,
            "suggested_search_keyword": suggested,
            "candidates": candidates,
            "lianjia_hint": lj_info,
        }))
    }

    pub fn discover_district_communities(
        &self,
        city_query: &str,
        district_query: &str,
        limit: usize,
    ) -> Result<Value> {
        let city_info = resolve_city(city_query).ok_or_else(|| {
            anyhow!("无法识别城市 '{city_query}'，请输入常见中文城市名（如：福州、厦门、北京、上海）")
        })?;
        let eff_limit = limit.clamp(5, 60);
        let raw_items = self
            .sources
            .discover_district_hot_communities(&city_info.fang_code, district_query, eff_limit)
            .map_err(|e| anyhow!("{e}"))?;

        let existing = self.db.list_communities(false)?;
        let existing_codes: HashSet<String> = existing
            .iter()
            .filter(|c| !c.fang_newcode.is_empty())
            .map(|c| c.fang_newcode.clone())
            .collect();
        let existing_names: HashSet<String> = existing
            .iter()
            .flat_map(|c| {
                let mut v = vec![c.display_name.trim().to_string()];
                if !c.search_keyword.trim().is_empty() {
                    v.push(c.search_keyword.trim().to_string());
                }
                v
            })
            .collect();

        let mut already_count = 0usize;
        let mut new_count = 0usize;
        let candidates: Vec<Value> = raw_items
            .into_iter()
            .enumerate()
            .map(|(idx, item)| {
                let name = item
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let newcode = item
                    .get("newcode")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let target_dist = item
                    .get("target_district")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .or_else(|| item.get("district").and_then(|v| v.as_str()))
                    .unwrap_or(district_query.trim())
                    .to_string();
                let already = (!newcode.is_empty() && existing_codes.contains(&newcode))
                    || existing_names.contains(&name);
                if already {
                    already_count += 1;
                } else {
                    new_count += 1;
                }
                json!({
                    "rank": idx + 1,
                    "name": name,
                    "fang_newcode": newcode,
                    "district": target_dist,
                    "raw_district": item.get("district").and_then(|v| v.as_str()).unwrap_or(""),
                    "bizcircle": item.get("bizcircle").and_then(|v| v.as_str()).unwrap_or(""),
                    "property_type": item.get("property_type").and_then(|v| v.as_str()).unwrap_or(""),
                    "build_year": item.get("build_year").and_then(|v| v.as_str()).unwrap_or(""),
                    "esf_hint": item.get("esf_hint").and_then(|v| v.as_str()).unwrap_or(""),
                    "esf_count": item.get("esf_count").and_then(|v| v.as_u64()).unwrap_or(0),
                    "benchmark_price_sqm": item.get("benchmark_price_sqm").cloned().unwrap_or(Value::Null),
                    "benchmark_mom_pct": item.get("benchmark_mom_pct").cloned().unwrap_or(Value::Null),
                    "already_monitored": already,
                })
            })
            .collect();

        Ok(json!({
            "city": city_info,
            "district": district_query.trim(),
            "limit": eff_limit,
            "total_found": candidates.len(),
            "already_count": already_count,
            "new_count": new_count,
            "candidates": candidates,
        }))
    }

    pub fn batch_add_communities(
        &self,
        city_query: &str,
        default_district: &str,
        items: Vec<BatchAddItem>,
        default_segment: &str,
    ) -> Result<Value> {
        let city_info = resolve_city(city_query).ok_or_else(|| {
            anyhow!("无法识别城市 '{city_query}'，请输入常见中文城市名（如：福州、厦门、北京、上海）")
        })?;
        self.ensure_default_watchlist()?;
        let existing = self.db.list_communities(false)?;
        let mut existing_codes: HashSet<String> = existing
            .iter()
            .filter(|c| !c.fang_newcode.is_empty())
            .map(|c| c.fang_newcode.clone())
            .collect();
        let mut existing_names: HashSet<String> = existing
            .iter()
            .map(|c| c.display_name.trim().to_string())
            .collect();

        let eff_seg_default = if default_segment.trim().is_empty() {
            "all"
        } else {
            default_segment.trim()
        };

        let mut added: Vec<Value> = Vec::new();
        let mut skipped: Vec<Value> = Vec::new();
        let mut failed: Vec<Value> = Vec::new();
        let mut added_ids: Vec<i64> = Vec::new();

        for raw in items {
            let name = raw.display_name.trim().to_string();
            if name.is_empty() {
                continue;
            }
            if existing_names.contains(&name)
                || (!raw.fang_newcode.trim().is_empty()
                    && existing_codes.contains(raw.fang_newcode.trim()))
            {
                skipped.push(json!({ "name": name, "reason": "已在监控清单中" }));
                continue;
            }

            let seg = if raw.property_segment.trim().is_empty() {
                eff_seg_default.to_string()
            } else {
                raw.property_segment.trim().to_string()
            };
            let dist = if !raw.district.trim().is_empty() {
                raw.district.trim().to_string()
            } else {
                default_district.trim().to_string()
            };
            let search_kw = if !raw.search_keyword.trim().is_empty() {
                raw.search_keyword.trim().to_string()
            } else {
                infer_search_keyword(&name)
            };
            let auto_disc = raw.fang_newcode.trim().is_empty();

            match self.add_community(AddCommunityInput {
                city: city_info.name.clone(),
                display_name: name.clone(),
                district: dist,
                search_keyword: search_kw,
                fang_newcode: raw.fang_newcode.trim().to_string(),
                source_preference: String::new(),
                match_keywords: Some(vec![name.clone()]),
                exclude_keywords: None,
                property_segment: seg,
                min_area: None,
                max_area: None,
                room_counts: None,
                title_include_keywords: None,
                title_exclude_keywords: None,
                dedup_similar: true,
                sale_discount_pct: None,
                vacancy_months: None,
                annual_holding_cost_sqm: None,
                tx_cost_pct: None,
                notes: raw.notes,
                auto_discover: auto_disc,
            }) {
                Ok(res) => {
                    if let Some(comm) = res.get("community") {
                        if let Some(cid) = comm.get("id").and_then(|v| v.as_i64()) {
                            added_ids.push(cid);
                        }
                        if let Some(nc) = comm.get("fang_newcode").and_then(|v| v.as_str()) {
                            if !nc.is_empty() {
                                existing_codes.insert(nc.to_string());
                            }
                        }
                        existing_names.insert(name.clone());
                        added.push(comm.clone());
                    }
                }
                Err(e) => {
                    failed.push(json!({ "name": name, "error": e.to_string() }));
                }
            }
        }

        let total_watchlist = self.db.list_communities(false)?.len();
        Ok(json!({
            "added_count": added.len(),
            "skipped_count": skipped.len(),
            "failed_count": failed.len(),
            "added": added,
            "skipped": skipped,
            "failed": failed,
            "added_ids": added_ids,
            "total_watchlist": total_watchlist,
        }))
    }

    pub fn expand_districts(
        &self,
        city: &str,
        districts_csv: &str,
        limit: usize,
        do_sync: bool,
    ) -> Value {
        let limit = limit.clamp(5, 50);
        let mut report = Vec::new();
        let mut all_added_ids: Vec<i64> = Vec::new();

        for raw_dist in districts_csv.split([',', '，']) {
            let dist = raw_dist.trim();
            if dist.is_empty() {
                continue;
            }
            let existing = self.db.list_communities(false).unwrap_or_default();
            let existing_distinct: HashSet<String> = existing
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
                report.push(json!({
                    "district": dist,
                    "before": current_n,
                    "target": limit,
                    "added_count": 0,
                    "status": "already_at_target"
                }));
                continue;
            }
            let fetch_n = (limit + 14).min(55);
            match self.discover_district_communities(city, dist, fetch_n) {
                Ok(disc) => {
                    let cands = disc
                        .get("candidates")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    let batch_items: Vec<BatchAddItem> = cands
                        .into_iter()
                        .filter(|c| {
                            !c.get("already_monitored")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false)
                        })
                        .take(need)
                        .map(|c| {
                            let name = c
                                .get("name")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            let biz = c.get("bizcircle").and_then(|v| v.as_str()).unwrap_or("");
                            let yr = c.get("build_year").and_then(|v| v.as_str()).unwrap_or("");
                            let yr_str = if !yr.is_empty() {
                                format!("{yr}年")
                            } else {
                                String::new()
                            };
                            let notes = [biz, yr_str.as_str()]
                                .into_iter()
                                .filter(|s| !s.is_empty())
                                .collect::<Vec<_>>()
                                .join(" · ");
                            BatchAddItem {
                                display_name: name.clone(),
                                district: dist.to_string(),
                                search_keyword: name,
                                fang_newcode: c
                                    .get("fang_newcode")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string(),
                                property_segment: "all".to_string(),
                                notes,
                            }
                        })
                        .collect();
                    match self.batch_add_communities(city, dist, batch_items, "all") {
                        Ok(res) => {
                            if let Some(ids) = res.get("added_ids").and_then(|v| v.as_array()) {
                                for id in ids.iter().filter_map(|x| x.as_i64()) {
                                    all_added_ids.push(id);
                                }
                            }
                            report.push(json!({
                                "district": dist,
                                "before": current_n,
                                "target": limit,
                                "added_count": res.get("added_count"),
                                "skipped_count": res.get("skipped_count"),
                            }));
                        }
                        Err(e) => report.push(json!({"district": dist, "error": e.to_string()})),
                    }
                }
                Err(e) => report.push(json!({"district": dist, "error": e.to_string()})),
            }
        }

        let sync_res = if do_sync && !all_added_ids.is_empty() {
            match self.sync_subset(Some(all_added_ids.clone()), None, false, "cli_expand", None) {
                Ok(v) => Some(v),
                Err(e) => Some(json!({"error": e.to_string()})),
            }
        } else {
            None
        };

        json!({
            "city": city,
            "target_per_district": limit,
            "total_added": all_added_ids.len(),
            "districts": report,
            "sync": sync_res,
        })
    }

    pub(crate) fn add_community(&self, input: AddCommunityInput) -> Result<Value> {
        let city_info = resolve_city(&input.city)
            .ok_or_else(|| anyhow!("无法识别城市 '{}'，请检查城市名称", input.city))?;

        let display_name = input.display_name.trim().to_string();
        if display_name.is_empty() {
            return Err(anyhow!("小区显示名称不能为空"));
        }

        let eff_search = if !input.search_keyword.trim().is_empty() {
            input.search_keyword.trim().to_string()
        } else {
            infer_search_keyword(&display_name)
        };
        let mut eff_match: Vec<String> = input
            .match_keywords
            .unwrap_or_default()
            .into_iter()
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
            .collect();
        let mut eff_district = input.district.trim().to_string();
        let mut eff_newcode = input.fang_newcode.trim().to_string();
        let seg = if input.property_segment.trim().is_empty() {
            "all".to_string()
        } else {
            input.property_segment.trim().to_string()
        };

        let mut min_area = input.min_area;
        let mut max_area = input.max_area;
        if seg == "apartment" && min_area.is_none() && max_area.is_none() {
            min_area = Some(15.0);
            max_area = Some(65.0);
        } else if seg == "residential" && min_area.is_none() && max_area.is_none() {
            min_area = Some(66.0);
            max_area = Some(220.0);
        }

        let cost_defaults = default_cost_params(&seg);

        if input.auto_discover && (eff_newcode.is_empty() || eff_match.is_empty()) {
            if let Ok(found) = self
                .sources
                .search_fang_communities(&city_info.fang_code, &eff_search)
            {
                if let Some(top) = input::select_fang_candidate(&found, &display_name, &eff_match) {
                    if eff_newcode.is_empty() {
                        eff_newcode = top
                            .get("newcode")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                    }
                    if eff_district.is_empty() {
                        eff_district = top
                            .get("district")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                    }
                    if eff_match.is_empty() {
                        if let Some(n) = top.get("name").and_then(|v| v.as_str()) {
                            if !n.is_empty() {
                                eff_match.push(n.to_string());
                            }
                        }
                        if let Some(mq) = top.get("matched_query").and_then(|v| v.as_str()) {
                            if !mq.is_empty() && !eff_match.iter().any(|x| x == mq) {
                                eff_match.push(mq.to_string());
                            }
                        }
                    }
                }
            }
        }

        if eff_match.is_empty() {
            eff_match.push(eff_search.clone());
        }

        let comm = Community {
            id: None,
            display_name,
            province: city_info.province,
            city: city_info.name,
            city_code: city_info.fang_code,
            district: eff_district,
            search_keyword: eff_search,
            fang_newcode: eff_newcode,
            source_preference: input.source_preference.trim().to_string(),
            match_keywords: eff_match,
            exclude_keywords: input
                .exclude_keywords
                .unwrap_or_default()
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            property_segment: seg,
            min_area,
            max_area,
            room_counts: input.room_counts.unwrap_or_default(),
            title_include_keywords: input
                .title_include_keywords
                .unwrap_or_default()
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            title_exclude_keywords: input
                .title_exclude_keywords
                .unwrap_or_default()
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            dedup_similar: input.dedup_similar,
            sale_discount_pct: input.sale_discount_pct.unwrap_or(cost_defaults.sale_discount_pct),
            vacancy_months: input.vacancy_months.unwrap_or(cost_defaults.vacancy_months),
            annual_holding_cost_sqm: input
                .annual_holding_cost_sqm
                .unwrap_or(cost_defaults.annual_holding_cost_sqm),
            tx_cost_pct: input.tx_cost_pct.unwrap_or(cost_defaults.tx_cost_pct),
            enabled: true,
            notes: input.notes.trim().to_string(),
            latitude: None,
            longitude: None,
            geo_source: String::new(),
            geo_address: String::new(),
            geo_bizcircle: String::new(),
            geo_updated_at: String::new(),
            created_at: String::new(),
            updated_at: String::new(),
        };

        let created = self.db.create_community(comm)?;

        Ok(json!({
            "community": created,
            "sync": Value::Null,
        }))
    }

    pub(crate) fn update_community_and_recalc(
        &self,
        community_id: i64,
        patch: &Value,
    ) -> Result<Value> {
        let empty = Map::new();
        let fields = patch.as_object().unwrap_or(&empty);
        let need_recalc = [
            "sale_discount_pct",
            "vacancy_months",
            "annual_holding_cost_sqm",
            "tx_cost_pct",
        ]
        .iter()
        .any(|k| fields.contains_key(*k));

        let mut comm = self
            .db
            .get_community(community_id)?
            .ok_or_else(|| anyhow!("小区不存在"))?;
        CommunityPatch::from_json(fields).apply_to(&mut comm);
        let updated = self
            .db
            .update_community_record(&comm)?
            .ok_or_else(|| anyhow!("小区不存在"))?;
        let recalc = if need_recalc {
            match self.recalculate_net_yield_history(community_id) {
                Ok(n) => n,
                Err(e) => {
                    append_log(
                        &self.paths.daily_log_path(),
                        "WARN",
                        &format!(
                            "Failed to recalculate net yield history for community #{community_id}: {e}"
                        ),
                    );
                    0
                }
            }
        } else {
            0
        };
        Ok(json!({ "community": updated, "recalculated_snapshots": recalc }))
    }

    fn recalculate_net_yield_history(&self, community_id: i64) -> Result<usize> {
        let Some(comm) = self.db.get_community(community_id)? else {
            return Ok(0);
        };
        let history = self.db.get_snapshots_history(community_id, 3650)?;
        let mut updated = 0usize;
        for snap in history {
            let Some(sid) = snap.id else { continue };
            let mut sale_basis = snap.sale_unit_median;
            if sale_basis.is_none()
                && snap
                    .source_meta
                    .get("yield_basis")
                    .and_then(|v| v.as_str())
                    == Some("benchmark_fallback")
            {
                sale_basis = snap.fang_benchmark_price;
            }
            let net = compute_net_yield(
                sale_basis,
                snap.rent_unit_median,
                comm.sale_discount_pct,
                comm.vacancy_months,
                comm.annual_holding_cost_sqm,
                comm.tx_cost_pct,
            );
            self.db.update_snapshot_net_metrics(
                sid,
                net.net_annual_yield_pct,
                net.net_payback_years,
                net.effective_sale_unit,
                net.effective_net_rent_annual,
            )?;
            updated += 1;
        }
        Ok(updated)
    }

    pub fn get_overview(&self, history_days: i64) -> Result<Value> {
        self.ensure_default_watchlist()?;
        let communities = self.db.list_communities(false)?;
        let today = today_str();

        type DistrictCommunityEntry = (Community, Option<crate::models::DailySnapshot>);
        type DistrictGroupMap = BTreeMap<(String, String), Vec<DistrictCommunityEntry>>;

        let alert_cfg = self.load_alert_config();
        let recent_by_comm = self
            .db
            .get_recent_listings_all_communities(30)
            .unwrap_or_default();
        let dist_12m = self.district_12m_change_map();

        let mut items: Vec<Value> = Vec::with_capacity(communities.len());
        let mut dist_groups: DistrictGroupMap = BTreeMap::new();

        for comm in &communities {
            let cid = comm.id.unwrap_or(0);
            let history = self.db.get_snapshots_history(cid, history_days)?;
            let latest = history.last().cloned();
            let prev = if history.len() >= 2 {
                Some(history[history.len() - 2].clone())
            } else {
                None
            };
            let deltas = compute_deltas(latest.as_ref(), prev.as_ref());
            let synced_today = latest
                .as_ref()
                .map(|s| s.snapshot_date == today && s.status != "failed")
                .unwrap_or(false);

            let recent_listings = recent_by_comm.get(&cid).map(Vec::as_slice).unwrap_or(&[]);
            let dynamics = crate::analytics::compute_community_dynamics(
                comm,
                &history,
                recent_listings,
                alert_cfg.min_bargain_discount_pct,
            );
            let dist_chg = dist_12m
                .get(&comm.district)
                .or_else(|| dist_12m.get("全城"))
                .copied();
            let assessment = crate::analytics::compute_asset_assessment(
                comm,
                latest.as_ref(),
                &dynamics,
                dist_chg,
            );

            let history_points: Vec<Value> = history
                .iter()
                .map(|h| {
                    json!({
                        "date": h.snapshot_date,
                        "annual_yield_pct": h.annual_yield_pct,
                        "net_annual_yield_pct": h.net_annual_yield_pct,
                        "sale_unit_median": h.sale_unit_median,
                        "rent_unit_median": h.rent_unit_median,
                        "price_to_monthly_rent": h.price_to_monthly_rent,
                        "sale_count_valid": h.sale_count_valid,
                        "rent_count_valid": h.rent_count_valid,
                    })
                })
                .collect();

            let dist_name = if comm.district.trim().is_empty() {
                "未分区".to_string()
            } else {
                comm.district.clone()
            };
            dist_groups
                .entry((comm.city.clone(), dist_name))
                .or_default()
                .push((comm.clone(), latest.clone()));

            items.push(json!({
                "community": comm,
                "latest": latest,
                "previous": prev,
                "deltas": deltas,
                "synced_today": synced_today,
                "history_points": history_points,
                "insights_summary": {
                    "total_score": assessment.total_score,
                    "grade": assessment.grade,
                    "yield_score": assessment.yield_score,
                    "liquidity_score": assessment.liquidity_score,
                    "durability_score": assessment.durability_score,
                    "sample_confidence": dynamics.sample_confidence,
                    "sample_confidence_label": dynamics.sample_confidence_label,
                    "dispersion_pct": dynamics.dispersion_pct,
                    "yield_driver": dynamics.yield_driver,
                    "yield_driver_label": dynamics.yield_driver_label,
                    "avg_sale_dom_days": dynamics.avg_sale_dom_days,
                    "price_cut_count": dynamics.price_cut_count,
                    "bargain_count": dynamics.bargains.len(),
                    "months_of_inventory": assessment.liquidity.months_of_inventory,
                    "property_rights_label": assessment.quality.property_rights_label,
                    "build_year": assessment.quality.build_year,
                    "risk_flag_count": assessment.quality.risk_flags.len(),
                },
            }));
        }

        let mut district_summary: Vec<Value> = Vec::new();
        for ((city_name, dist_name), grp) in dist_groups {
            let mut gross_vals = Vec::new();
            let mut net_vals = Vec::new();
            let mut sale_vals = Vec::new();
            let mut rent_vals = Vec::new();
            let mut projects = HashSet::new();
            let mut best: Option<(i64, String, f64)> = None;

            for (c, lat_opt) in &grp {
                let proj_key = if !c.fang_newcode.is_empty() {
                    c.fang_newcode.clone()
                } else {
                    c.search_keyword.clone()
                };
                projects.insert(proj_key);

                if let Some(s) = lat_opt {
                    if let Some(gy) = s.annual_yield_pct {
                        gross_vals.push(gy);
                        if best.as_ref().map(|b| gy > b.2).unwrap_or(true) {
                            best = Some((c.id.unwrap_or(0), c.display_name.clone(), gy));
                        }
                        if let Some(ny) = s.net_annual_yield_pct {
                            net_vals.push(ny);
                        }
                        if let Some(su) = s.sale_unit_median {
                            if su > 0.0 {
                                sale_vals.push(su);
                            }
                        }
                        if let Some(ru) = s.rent_unit_median {
                            if ru > 0.0 {
                                rent_vals.push(ru);
                            }
                        }
                    }
                }
            }

            let top_comm = best.map(|(id, display_name, annual_yield_pct)| {
                json!({
                    "id": id,
                    "display_name": display_name,
                    "annual_yield_pct": annual_yield_pct,
                })
            });

            district_summary.push(json!({
                "city": city_name,
                "district": dist_name,
                "item_count": grp.len(),
                "distinct_projects": projects.len(),
                "valid_count": gross_vals.len(),
                "median_gross_yield_pct": median_of(&gross_vals).map(|v| round_digits(v, 2)),
                "avg_gross_yield_pct": mean_of(&gross_vals).map(|v| round_digits(v, 2)),
                "median_net_yield_pct": median_of(&net_vals).map(|v| round_digits(v, 2)),
                "avg_net_yield_pct": mean_of(&net_vals).map(|v| round_digits(v, 2)),
                "median_sale_unit": median_of(&sale_vals).map(|v| round_digits(v, 0)),
                "median_rent_unit": median_of(&rent_vals).map(|v| round_digits(v, 2)),
                "top_community": top_comm,
            }));
        }

        district_summary.sort_by(|a, b| {
            let ag = a
                .get("median_gross_yield_pct")
                .and_then(|v| v.as_f64())
                .unwrap_or(-1.0);
            let bg = b
                .get("median_gross_yield_pct")
                .and_then(|v| v.as_f64())
                .unwrap_or(-1.0);
            bg.total_cmp(&ag).then_with(|| {
                let ad = a.get("district").and_then(|v| v.as_str()).unwrap_or("");
                let bd = b.get("district").and_then(|v| v.as_str()).unwrap_or("");
                ad.cmp(bd)
            })
        });

        let enabled_communities = communities.iter().filter(|c| c.enabled).count();
        let recent_runs = self.db.list_sync_runs(10)?;
        let market_price_history = self.db.get_market_price_history(None, 12).unwrap_or_default();
        let source_status = self.get_source_config_status();

        Ok(json!({
            "today": today,
            "total_communities": communities.len(),
            "enabled_communities": enabled_communities,
            "items": items,
            "district_summary": district_summary,
            "market_price_history": market_price_history,
            "recent_runs": recent_runs,
            "source_status": source_status,
        }))
    }

    pub fn export_data(&self, fmt: &str, community_id: Option<i64>, days: i64) -> Result<String> {
        let communities: Vec<Community> = match community_id {
            Some(cid) => self.db.get_community(cid)?.into_iter().collect(),
            None => self.db.list_communities(false)?,
        };

        let mut rows: Vec<Value> = Vec::new();
        for comm in &communities {
            let cid = comm.id.unwrap_or(0);
            let rooms_str = comm
                .room_counts
                .iter()
                .map(|x| x.to_string())
                .collect::<Vec<_>>()
                .join(",");
            for snap in self.db.get_snapshots_history(cid, days)? {
                rows.push(json!({
                    "snapshot_date": snap.snapshot_date,
                    "community_id": cid,
                    "province": comm.province,
                    "city": comm.city,
                    "district": comm.district,
                    "display_name": comm.display_name,
                    "property_segment": comm.property_segment,
                    "room_counts": rooms_str,
                    "dedup_similar": comm.dedup_similar,
                    "annual_yield_pct": snap.annual_yield_pct,
                    "net_annual_yield_pct": snap.net_annual_yield_pct,
                    "annual_yield_trimmed_pct": snap.annual_yield_trimmed_pct,
                    "price_to_monthly_rent": snap.price_to_monthly_rent,
                    "payback_years": snap.payback_years,
                    "net_payback_years": snap.net_payback_years,
                    "sale_unit_median": snap.sale_unit_median,
                    "effective_sale_unit": snap.effective_sale_unit,
                    "sale_total_median_wan": snap.sale_total_median_wan,
                    "sale_area_median": snap.sale_area_median,
                    "sale_count_valid": snap.sale_count_valid,
                    "sale_count_deduped": snap.sale_count_deduped,
                    "fang_benchmark_price": snap.fang_benchmark_price,
                    "rent_unit_median": snap.rent_unit_median,
                    "effective_net_rent_annual": snap.effective_net_rent_annual,
                    "rent_monthly_median": snap.rent_monthly_median,
                    "rent_area_median": snap.rent_area_median,
                    "rent_count_valid": snap.rent_count_valid,
                    "rent_count_deduped": snap.rent_count_deduped,
                    "lj_sale_count": snap.lj_sale_count,
                    "lj_rent_count": snap.lj_rent_count,
                    "status": snap.status,
                    "fetched_at": snap.fetched_at,
                }));
            }
        }

        if fmt.eq_ignore_ascii_case("json") {
            return Ok(serde_json::to_string_pretty(&rows)?);
        }

        let headers = [
            "snapshot_date", "community_id", "province", "city", "district",
            "display_name", "property_segment", "room_counts", "dedup_similar",
            "annual_yield_pct", "net_annual_yield_pct", "annual_yield_trimmed_pct",
            "price_to_monthly_rent", "payback_years", "net_payback_years",
            "sale_unit_median", "effective_sale_unit", "sale_total_median_wan",
            "sale_area_median", "sale_count_valid", "sale_count_deduped",
            "fang_benchmark_price", "rent_unit_median", "effective_net_rent_annual",
            "rent_monthly_median", "rent_area_median", "rent_count_valid",
            "rent_count_deduped", "lj_sale_count", "lj_rent_count",
            "status", "fetched_at",
        ];

        let mut wtr = csv::WriterBuilder::new()
            .terminator(csv::Terminator::Any(b'\n'))
            .from_writer(Vec::new());
        wtr.write_record(headers)?;
        for r in &rows {
            let rec: Vec<String> = headers
                .iter()
                .map(|k| match r.get(*k) {
                    None | Some(Value::Null) => String::new(),
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Bool(b)) => {
                        if *b {
                            "True".to_string()
                        } else {
                            "False".to_string()
                        }
                    }
                    Some(v) => v.to_string(),
                })
                .collect();
            wtr.write_record(&rec)?;
        }
        let body = String::from_utf8(wtr.into_inner()?)?;
        Ok(format!("\u{feff}{body}"))
    }
}

#[cfg(test)]
mod beike_cookie_edit_tests {
    use super::*;
    use crate::beike::session::beike_captcha_error;
    use crate::http_client::HttpError;

    fn test_paths(dir: &tempfile::TempDir) -> AppPaths {
        AppPaths {
            root_dir: dir.path().into(),
            data_dir: dir.path().into(),
            db_path: dir.path().join("test.db"),
            log_dir: dir.path().join("logs"),
            frontend_dir: dir.path().join("frontend"),
            exe_path: dir.path().join("test.exe"),
        }
    }

    fn beike_entry(status: &Value) -> &Value {
        status["sources"].as_array().unwrap().iter().find(|row| row["id"] == "beike").unwrap()
    }

    #[test]
    fn legacy_response_cookie_is_ignored_until_replaced_or_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_paths(&dir);
        let open = || HomeViewerService::new(paths.clone()).unwrap();
        let saved = json!({"beike":"fixture=old; Path=/; SameSite=Lax", "fang":"other=fixture"}).to_string();
        let seed = || Database::open(&paths.db_path).unwrap().set_setting(SETTING_SOURCE_COOKIES, &saved).unwrap();

        seed();
        let svc = open();
        let status = svc.get_source_config_status();
        let entry = beike_entry(&status);
        assert_eq!(entry["cookie_configured"], false);
        assert_eq!(entry["cookie_len"], 0);
        assert_eq!(
            entry["cookie_config_error"],
            validate_beike_cookie_header("fixture=old; Path=/; SameSite=Lax").unwrap_err(),
        );
        assert!(!status.to_string().contains("fixture=old"));
        assert_eq!(svc.beike_session_mode(), "guest");
        assert_eq!(svc.db.get_setting(SETTING_SOURCE_COOKIES).unwrap().as_deref(), Some(saved.as_str()));
        svc.sources.telemetry.record_error("beike", &HttpError::AuthRequired("login".into()), 1);
        let status = svc.update_source_cookie(&json!({"source_id":"beike", "cookie":""})).unwrap();
        assert!(beike_entry(&status).get("cookie_config_error").is_none());
        assert_eq!(svc.sources.telemetry.get_entry_json("beike")["state"], "needs_cookie");
        let cleared: Value = serde_json::from_str(&svc.db.get_setting(SETTING_SOURCE_COOKIES).unwrap().unwrap()).unwrap();
        assert_eq!(cleared, json!({"fang":"other=fixture"}));
        assert_eq!(open().beike_session_mode(), "guest");

        seed();
        let svc = open();
        let status = svc.update_source_cookie(&json!({"source_id":"beike", "cookie":"fixture=new"})).unwrap();
        assert!(beike_entry(&status).get("cookie_config_error").is_none());
        let restored = open();
        assert_eq!(restored.beike_session_mode(), "configured");
        assert!(restored.sources.has_platform_cookie("fang"));
    }

    #[test]
    fn saving_a_beike_cookie_preserves_existing_gates_except_changed_login() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_paths(&dir);
        let open =
            || HomeViewerService::from_db(Database::open(&paths.db_path).unwrap(), paths.clone());
        let svc = open();
        let save = |service: &HomeViewerService, value: &str| {
            service
                .update_source_cookie(&json!({"source_id":"beike", "cookie":value}))
                .unwrap();
        };
        save(&svc, "fixture=a");
        svc.sources
            .telemetry
            .record_error("beike", &HttpError::AuthRequired("401".into()), 1);
        save(&svc, "Cookie: fixture=a");
        assert_eq!(
            svc.sources.telemetry.get_entry_json("beike")["state"],
            "needs_cookie"
        );
        save(&svc, "fixture=b");
        assert_eq!(
            svc.sources.telemetry.get_entry_json("beike")["state"],
            "healthy"
        );

        let page = "https://fz.ke.com/ershoufang/";
        svc.sources
            .telemetry
            .record_error("beike", &beike_captcha_error(page), 1);
        let before = svc.sources.telemetry.export_json();
        save(&svc, "fixture=c");
        let restored = open();
        assert_eq!(restored.sources.telemetry.export_json(), before);
        save(&restored, "");
        assert!(!restored.sources.has_platform_cookie("beike"));
        assert_eq!(open().sources.telemetry.export_json(), before);
    }

    #[test]
    fn desktop_behavior_persists_close_to_tray_setting() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths {
            root_dir: dir.path().to_path_buf(),
            data_dir: dir.path().join("data"),
            db_path: dir.path().join("data").join("test.db"),
            log_dir: dir.path().join("logs"),
            frontend_dir: dir.path().join("frontend"),
            exe_path: dir.path().join("test.exe"),
        };
        let open =
            || HomeViewerService::from_db(Database::open(&paths.db_path).unwrap(), paths.clone());
        let svc = open();
        assert!(!svc.load_desktop_behavior().close_to_tray);
        let updated = svc
            .update_desktop_behavior(&json!({ "close_to_tray": true }))
            .unwrap();
        assert!(updated.close_to_tray);
        assert!(open().load_desktop_behavior().close_to_tray);
        let disabled = svc
            .update_desktop_behavior(&json!({ "close_to_tray": false }))
            .unwrap();
        assert!(!disabled.close_to_tray);
        assert!(!open().load_desktop_behavior().close_to_tray);
    }
}
