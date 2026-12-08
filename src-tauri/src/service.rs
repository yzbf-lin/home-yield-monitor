use crate::analytics::{
    compute_daily_snapshot, compute_deltas, compute_net_yield, mean_of, median_of, round_digits,
    SnapshotContext,
};
use crate::cities::resolve_city;
use crate::config::{append_log, now_iso, today_str, AppPaths};
use crate::db::{Database, SyncRecoveryPolicy};
use crate::fang::DISCOVERY_SUFFIXES;
use crate::http_client::PoliteHttpClient;
use crate::models::{default_cost_params, Community};
use crate::sources::{
    compute_source_breakdown, PlatformProgress, RawSourcePool, SourceAlert, SourceConfig,
    SourceManager,
};
use anyhow::{anyhow, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;

static RE_PARENS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\([^)]*\)|（[^）]*）").unwrap());

fn infer_search_keyword(name: &str) -> String {
    let cleaned = RE_PARENS.replace_all(name, "").trim().to_string();
    for suf in DISCOVERY_SUFFIXES {
        if let Some(stem) = cleaned.strip_suffix(suf) {
            if stem.chars().count() >= 2 {
                return stem.trim().to_string();
            }
        }
    }
    if cleaned.is_empty() {
        name.trim().to_string()
    } else {
        cleaned
    }
}

pub(crate) fn parse_opt_f64(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

pub(crate) fn parse_str_vec(v: Option<&Value>) -> Option<Vec<String>> {
    let arr = v?.as_array()?;
    Some(
        arr.iter()
            .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect(),
    )
}

pub(crate) fn parse_int_vec(v: Option<&Value>) -> Option<Vec<i32>> {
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

pub(crate) fn parse_batch_add_items(payload: &Value) -> Vec<BatchAddItem> {
    let Some(raw_items) = payload.get("items").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut items = Vec::with_capacity(raw_items.len());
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
    items
}

#[derive(Debug, Clone, Deserialize)]
pub struct BatchAddItem {
    pub display_name: String,
    #[serde(default)]
    pub district: String,
    #[serde(default)]
    pub search_keyword: String,
    #[serde(default)]
    pub fang_newcode: String,
    #[serde(default)]
    pub property_segment: String,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone)]
pub(crate) struct AddCommunityInput {
    pub(crate) city: String,
    pub(crate) display_name: String,
    pub(crate) district: String,
    pub(crate) search_keyword: String,
    pub(crate) fang_newcode: String,
    pub(crate) source_preference: String,
    pub(crate) match_keywords: Option<Vec<String>>,
    pub(crate) exclude_keywords: Option<Vec<String>>,
    pub(crate) property_segment: String,
    pub(crate) min_area: Option<f64>,
    pub(crate) max_area: Option<f64>,
    pub(crate) room_counts: Option<Vec<i32>>,
    pub(crate) title_include_keywords: Option<Vec<String>>,
    pub(crate) title_exclude_keywords: Option<Vec<String>>,
    pub(crate) dedup_similar: bool,
    pub(crate) sale_discount_pct: Option<f64>,
    pub(crate) vacancy_months: Option<f64>,
    pub(crate) annual_holding_cost_sqm: Option<f64>,
    pub(crate) tx_cost_pct: Option<f64>,
    pub(crate) notes: String,
    pub(crate) auto_discover: bool,
}

impl AddCommunityInput {
    pub(crate) fn from_json(payload: &Value) -> Self {
        Self {
            city: payload
                .get("city")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            display_name: payload
                .get("display_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            district: payload
                .get("district")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            search_keyword: payload
                .get("search_keyword")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            fang_newcode: payload
                .get("fang_newcode")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            source_preference: payload
                .get("source_preference")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            match_keywords: parse_str_vec(payload.get("match_keywords")),
            exclude_keywords: parse_str_vec(payload.get("exclude_keywords")),
            property_segment: payload
                .get("property_segment")
                .and_then(|v| v.as_str())
                .unwrap_or("all")
                .to_string(),
            min_area: parse_opt_f64(payload.get("min_area")),
            max_area: parse_opt_f64(payload.get("max_area")),
            room_counts: parse_int_vec(payload.get("room_counts")),
            title_include_keywords: parse_str_vec(payload.get("title_include_keywords")),
            title_exclude_keywords: parse_str_vec(payload.get("title_exclude_keywords")),
            dedup_similar: payload
                .get("dedup_similar")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            sale_discount_pct: parse_opt_f64(payload.get("sale_discount_pct")),
            vacancy_months: parse_opt_f64(payload.get("vacancy_months")),
            annual_holding_cost_sqm: parse_opt_f64(payload.get("annual_holding_cost_sqm")),
            tx_cost_pct: parse_opt_f64(payload.get("tx_cost_pct")),
            notes: payload
                .get("notes")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            auto_discover: payload
                .get("auto_discover")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
        }
    }
}

const SETTING_DATA_SOURCE_CONFIG: &str = "data_source_config";

#[cfg(test)]
mod beike_cookie_edit_tests {
    use super::*;
    use crate::http_client::HttpError;

    #[test]
    fn saving_a_beike_cookie_preserves_existing_gates_except_changed_login() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths {
            root_dir: dir.path().into(),
            data_dir: dir.path().into(),
            db_path: dir.path().join("test.db"),
            log_dir: dir.path().join("logs"),
            frontend_dir: dir.path().join("frontend"),
            exe_path: dir.path().join("test.exe"),
        };
        let open = || HomeViewerService::from_db(Database::open(&paths.db_path).unwrap(), paths.clone());
        let svc = open();
        let save = |service: &HomeViewerService, value: &str| {
            service.update_source_cookie(&json!({"source_id":"beike", "cookie":value})).unwrap();
        };
        save(&svc, "fixture=a");
        svc.sources.telemetry.record_error("beike", &HttpError::AuthRequired("401".into()), 1);
        save(&svc, "Cookie: fixture=a");
        assert_eq!(svc.sources.telemetry.get_entry_json("beike")["state"], "needs_cookie");
        save(&svc, "fixture=b");
        assert_eq!(svc.sources.telemetry.get_entry_json("beike")["state"], "healthy");

        let page = "https://fz.ke.com/ershoufang/";
        svc.sources.telemetry.record_error("beike", &HttpError::beike_captcha(page), 1);
        let before = svc.sources.telemetry.export_json();
        save(&svc, "fixture=c");
        let restored = open();
        assert_eq!(restored.sources.telemetry.export_json(), before);
        save(&restored, "");
        assert!(!restored.sources.http.has_platform_cookie("beike"));
        assert_eq!(open().sources.telemetry.export_json(), before);
    }
}
const SETTING_SOURCE_TELEMETRY: &str = "source_health_telemetry";
const SETTING_SOURCE_COOKIES: &str = "source_cookies";

pub struct HomeViewerService {
    pub(crate) paths: AppPaths,
    pub db: Database,
    pub sources: SourceManager,
}

impl HomeViewerService {
    pub fn new(paths: AppPaths) -> Result<Self> {
        let db = Database::open(&paths.db_path)?;
        Ok(Self::from_db(db, paths))
    }

    pub fn from_db(db: Database, paths: AppPaths) -> Self {
        let http = Arc::new(PoliteHttpClient::new());
        let sources = SourceManager::new(http);
        let svc = Self { paths, db, sources };
        svc.load_persisted_telemetry();
        svc.load_persisted_cookies();
        svc
    }

    fn load_persisted_cookies(&self) {
        if let Ok(Some(raw)) = self.db.get_setting(SETTING_SOURCE_COOKIES) {
            if let Ok(map) = serde_json::from_str::<HashMap<String, String>>(&raw) {
                self.sources.http.load_platform_cookies(&map);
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
            && matches!(entry["state"].as_str(), Some("circuit_open" | "half_open"))
        {
            if let (Some(at), Some(prefix)) = (
                entry["last_error_at"].as_str(),
                entry["last_error"].as_str().and_then(|s| s.strip_suffix('…')),
            ) {
                if entry["last_ok_at"].as_str().unwrap_or("") < at
                    && crate::http_client::is_legacy_beike_captcha(prefix)
                {
                    if let Ok(Some(page)) = self.db.legacy_beike_page_at(at, prefix) {
                        val["entries"]["beike"]["verification_page"] = json!(page);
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
        let catalog = self.sources.catalog(&cfg);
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
        if !matches!(
            sid.as_str(),
            "beike" | "xingfuli" | "anjuke" | "wuba" | "fang"
        ) {
            return Err(anyhow!(
                "不支持为数据源 '{sid}' 配置 Cookie（支持：beike / anjuke / wuba / xingfuli / fang）"
            ));
        }

        let raw_cookie = payload
            .get("cookie")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let mut clean = raw_cookie
            .replace(['\r', '\n'], "")
            .trim()
            .to_string();
        if clean.get(..7).is_some_and(|prefix| prefix.eq_ignore_ascii_case("cookie:")) {
            clean = clean[7..].trim().to_string();
        }
        if sid == "beike" && !clean.is_empty() {
            let mut pairs = clean.split(';').map(str::trim).filter(|p| !p.is_empty()).peekable();
            if !clean.is_ascii() || pairs.peek().is_none()
                || pairs.any(|p| cookie_store::RawCookie::parse(p).is_err())
                || reqwest::header::HeaderValue::from_str(&clean).is_err()
            {
                return Err(anyhow!("请输入贝壳请求头中的 Cookie，格式为 name=value，多项用分号分隔"));
            }
        }

        let mut map: HashMap<String, String> = self
            .db
            .get_setting(SETTING_SOURCE_COOKIES)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<HashMap<String, String>>(&raw).ok())
            .unwrap_or_default();

        if sid == "beike" {
            self.refresh_telemetry_if_newer_in_db();
            if map.get(&sid).map(String::as_str).unwrap_or_default() == clean {
                return Ok(self.get_source_config_status());
            }
        }
        if clean.is_empty() {
            map.remove(&sid);
        } else {
            map.insert(sid.clone(), clean.clone());
        }
        self.db
            .set_setting(SETTING_SOURCE_COOKIES, &serde_json::to_string(&map)?)?;

        self.sources.http.set_platform_cookie(&sid, &clean);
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
        if self.sources.http.has_platform_cookie("beike") {
            "configured"
        } else {
            "guest"
        }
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
            .lianjia
            .fetch_supply_info(Some(&city_info), &infer_search_keyword(kw));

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
            .fang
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
                .fang
                .search_communities(&city_info.fang_code, &eff_search)
            {
                if let Some(top) = found.first() {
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
            created_at: String::new(),
            updated_at: String::new(),
        };

        let created = self.db.create_community(comm)?;

        Ok(json!({
            "community": created,
            "sync": Value::Null,
        }))
    }

    pub(crate) fn update_community_and_recalc(&self, community_id: i64, patch: &Value) -> Result<Value> {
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

        let updated = self
            .db
            .update_community(community_id, fields)?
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
                .fang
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
        self.sync_subset(None, None, force, trigger_type, snapshot_date, None)
    }

    pub fn sync_subset(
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

    pub fn get_overview(&self, history_days: i64) -> Result<Value> {
        self.ensure_default_watchlist()?;
        let communities = self.db.list_communities(false)?;
        let today = today_str();

        type DistrictCommunityEntry = (Community, Option<crate::models::DailySnapshot>);
        type DistrictGroupMap = BTreeMap<(String, String), Vec<DistrictCommunityEntry>>;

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
                    Some(Value::Bool(b)) => if *b { "True".to_string() } else { "False".to_string() },
                    Some(v) => v.to_string(),
                })
                .collect();
            wtr.write_record(&rec)?;
        }
        let body = String::from_utf8(wtr.into_inner()?)?;
        Ok(format!("\u{feff}{body}"))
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
pub struct SyncState {
    running: bool,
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

pub(crate) struct SyncCoordinator {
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

    pub(crate) fn start_async(&self, community_id: Option<i64>, force: bool, trigger_type: &str) -> bool {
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
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.running {
                return false;
            }
            guard.running = true;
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
                svc.sync_subset(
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
        if !snap.running {
            self.service.refresh_telemetry_if_newer_in_db();
        }
        snap.source_health = self.service.sources.telemetry.snapshot_summary_json();
        snap.source_alerts = self.service.sources.telemetry.recent_alerts(10);
        snap
    }
}
