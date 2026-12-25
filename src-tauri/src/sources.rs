mod batch;
mod telemetry;
mod verify;

pub(crate) use batch::PlatformProgress;
pub use batch::{
    ChannelFetchOutcome, CommunityAssembledData, RawSourcePool, SingleFetchRecord,
};
pub(crate) use telemetry::HealthState;
pub use telemetry::{SourceAlert, SourceHealthRegistry};

use crate::analytics::norm_name;
use crate::anjuke::{Five8FamilyCollector, ANJUKE_SPEC, WUBA_SPEC};
use crate::beike::BeikeCollector;
use crate::cities::{count_cities_for_source, CityInfo};
use crate::config::now_iso;
use crate::fang::{FangCollector, MarketPriceSeries};
use crate::fc917::Fc917Collector;
use crate::five_i_five_j::FiveIFiveJCollector;
use crate::http_client::{HttpError, PoliteHttpClient};
use crate::lianjia::LianjiaCollector;
use crate::models::{source_display_name, LianjiaSupplyInfo};
use crate::xingfuli::XingfuliCollector;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Instant;

struct SourceSpec {
    id: &'static str,
    name: &'static str,
    short_name: &'static str,
    tier: &'static str,
    cookie_supported: bool,
    login_url: &'static str,
    default_note: &'static str,
    description: &'static str,
    channels: &'static [&'static str],
}

const SOURCE_SPECS: &[SourceSpec] = &[
    SourceSpec {
        id: "beike",
        name: "贝壳找房 (ke.com)",
        short_name: "贝壳找房",
        tier: "core",
        cookie_supported: true,
        login_url: "https://fz.ke.com/",
        default_note: "公开挂牌可直接查询，遇到登录要求时提示",
        description: "支持二手房、整租和小区参考均价。应用在本次运行中接收贝壳下发的 Cookie 更新。",
        channels: &["sale", "rent", "benchmark", "search"],
    },
    SourceSpec {
        id: "xingfuli",
        name: "幸福里 (m.xflapp.com)",
        short_name: "幸福里",
        tier: "core",
        cookie_supported: true,
        login_url: "https://m.xflapp.com/",
        default_note: "零验证码纯 JSON 直连 · 1.0~1.3s 礼貌抖动",
        description: "字节跳动旗下房产平台，全国公开 JSON 接口直连，支持按小区 ID 精准拉取二手房、整租与近 6 月综合参考均价。",
        channels: &["sale", "rent", "benchmark", "search"],
    },
    SourceSpec {
        id: "fang",
        name: "房天下 (Fang.com)",
        short_name: "房天下",
        tier: "supplement",
        cookie_supported: true,
        login_url: "https://m.fang.com/",
        default_note: "移动/PC 双端正常 · 单线程抖动限速",
        description: "全国 623 城二手房、整租及小区参考均价主力数据源，支持区域热门楼盘自动发现。",
        channels: &["sale", "rent", "benchmark", "search", "hot_districts"],
    },
    SourceSpec {
        id: "917fc",
        name: "917房产网 (917fc.com)",
        short_name: "917房产网",
        tier: "supplement",
        cookie_supported: false,
        login_url: "https://fz.917fc.com/",
        default_note: "零验证码直连 · 1.5~2.0s 礼貌抖动",
        description: "覆盖全国 252 城（福州/厦门/泉州等海西城市极强，含麦田房产与个人房东挂牌），支持二手房、整租与小区基准价。",
        channels: &["sale", "rent", "benchmark", "search"],
    },
    SourceSpec {
        id: "5i5j",
        name: "我爱我家 (m.5i5j.com)",
        short_name: "我爱我家",
        tier: "supplement",
        cookie_supported: false,
        login_url: "https://m.5i5j.com/",
        default_note: "零验证码直连 · 0.9~1.1s 礼貌抖动",
        description: "覆盖北京、上海、杭州、南京、苏州、天津、太原、无锡、南昌、常州 10 座核心一二线城市，直营经纪+相寓高真房源。",
        channels: &["sale", "rent", "benchmark", "search"],
    },
    SourceSpec {
        id: "anjuke",
        name: "安居客移动 (m.anjuke.com)",
        short_name: "安居客",
        tier: "supplement",
        cookie_supported: true,
        login_url: "https://m.anjuke.com/",
        default_note: "替补补充源 · 售/租全支持 · 58系共享 4.4~5.5s 抖动",
        description: "全国主流城市二手房、整租与小区均价替补补充源（支持粘贴本机登录 Cookie 提升稳定度，内置单批限额与遇风控即熔断）。",
        channels: &["sale", "rent", "benchmark", "search"],
    },
    SourceSpec {
        id: "wuba",
        name: "58同城移动 (m.58.com)",
        short_name: "58同城",
        tier: "supplement",
        cookie_supported: true,
        login_url: "https://m.58.com/",
        default_note: "替补补充源 · 售/租全支持 · 58系共享 4.4~5.5s 抖动",
        description: "全国主流城市二手房、整租与小区均价替补源（与安居客同属 58 系，共享礼貌限速防撞风控，跨源去重绝不重复计数）。",
        channels: &["sale", "rent", "benchmark", "search"],
    },
];

fn is_known_source(id: &str) -> bool {
    SOURCE_SPECS.iter().any(|s| s.id == id)
}

fn is_core_source(id: &str) -> bool {
    SOURCE_SPECS
        .iter()
        .any(|s| s.id == id && s.tier == "core")
}

fn source_tier(id: &str) -> &'static str {
    SOURCE_SPECS
        .iter()
        .find(|s| s.id == id)
        .map_or("supplement", |s| s.tier)
}

fn is_valid_strategy(s: &str) -> bool {
    matches!(s, "core_first" | "auto_fallback" | "multi_merge") || is_known_source(s)
}

pub(crate) fn supports_cookie(id: &str) -> bool {
    SOURCE_SPECS
        .iter()
        .any(|s| s.id == id && s.cookie_supported)
}

fn panic_payload_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

fn tag_search_results(
    mut list: Vec<Value>,
    source_id: &str,
    matched_query: Option<&str>,
) -> Vec<Value> {
    let label = source_display_name(source_id);
    for it in &mut list {
        if let Some(o) = it.as_object_mut() {
            o.insert("source".into(), json!(source_id));
            o.insert("source_label".into(), json!(label));
            if let Some(q) = matched_query {
                o.insert("matched_query".into(), json!(q));
            }
        }
    }
    list
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceConfig {
    #[serde(default = "default_strategy")]
    pub strategy: String,
    #[serde(default = "default_priority")]
    pub priority: Vec<String>,
    #[serde(default = "default_enabled")]
    pub enabled_sources: Vec<String>,
    #[serde(default = "default_min_samples")]
    pub min_samples_before_fallback: usize,
}

fn default_strategy() -> String {
    "xingfuli".to_string()
}

fn default_priority() -> Vec<String> {
    SOURCE_SPECS.iter().map(|s| s.id.to_string()).collect()
}

fn default_enabled() -> Vec<String> {
    SOURCE_SPECS.iter().map(|s| s.id.to_string()).collect()
}

fn default_min_samples() -> usize {
    3
}

impl Default for SourceConfig {
    fn default() -> Self {
        Self {
            strategy: default_strategy(),
            priority: default_priority(),
            enabled_sources: default_enabled(),
            min_samples_before_fallback: default_min_samples(),
        }
    }
}

impl SourceConfig {
    pub fn normalized(mut self) -> Self {
        if !is_valid_strategy(self.strategy.as_str()) {
            self.strategy = default_strategy();
        }
        let mut prio = Vec::new();
        for s in self.priority {
            if is_known_source(&s) && !prio.contains(&s) {
                prio.push(s);
            }
        }
        for spec in SOURCE_SPECS {
            if !prio.iter().any(|x| x == spec.id) {
                prio.push(spec.id.to_string());
            }
        }
        self.priority = prio;

        let mut enabled = Vec::new();
        for s in self.enabled_sources {
            if is_known_source(&s) && !enabled.contains(&s) {
                enabled.push(s);
            }
        }
        if enabled.is_empty() {
            enabled.push("xingfuli".to_string());
        }
        self.enabled_sources = enabled;
        self.min_samples_before_fallback = self.min_samples_before_fallback.clamp(1, 20);
        self
    }

    fn is_enabled(&self, id: &str) -> bool {
        self.enabled_sources.iter().any(|s| s == id)
    }
}

#[derive(Debug, Clone)]
pub struct SourcePlan {
    pub sources: Vec<String>,
    pub initial_wave_len: usize,
}

pub struct SourceManager {
    pub http: Arc<PoliteHttpClient>,
    fang: FangCollector,
    xingfuli: XingfuliCollector,
    fc917: Fc917Collector,
    wiwj: FiveIFiveJCollector,
    beike: BeikeCollector,
    anjuke: Five8FamilyCollector,
    wuba: Five8FamilyCollector,
    lianjia: LianjiaCollector,
    pub telemetry: SourceHealthRegistry,
    beike_manual_check: Mutex<()>,
}

impl SourceManager {
    pub(crate) fn new(http: Arc<PoliteHttpClient>) -> Self {
        Self {
            fang: FangCollector::new(Arc::clone(&http)),
            xingfuli: XingfuliCollector::new(Arc::clone(&http)),
            fc917: Fc917Collector::new(Arc::clone(&http)),
            wiwj: FiveIFiveJCollector::new(Arc::clone(&http)),
            beike: BeikeCollector::new(Arc::clone(&http)),
            anjuke: Five8FamilyCollector::new(Arc::clone(&http), &ANJUKE_SPEC),
            wuba: Five8FamilyCollector::new(Arc::clone(&http), &WUBA_SPEC),
            lianjia: LianjiaCollector::new(Arc::clone(&http)),
            http,
            telemetry: SourceHealthRegistry::new(),
            beike_manual_check: Mutex::new(()),
        }
    }

    pub(crate) fn beike_login_setting_changed(&self) {
        let mut state = self.telemetry.lock_state();
        if let Some(entry) = state.entries.get_mut("beike") {
            if matches!(entry.state, HealthState::CircuitOpen | HealthState::HalfOpen) {
                return;
            }
            self.beike.clear_login_requirement();
            if entry.state == HealthState::NeedsCookie && !self.beike.is_blocked() {
                entry.reset_breaker();
                state.updated_at = now_iso();
            }
        }
    }

    pub fn has_platform_cookie(&self, platform_id: &str) -> bool {
        if platform_id == "beike" {
            self.beike.has_cookie()
        } else {
            self.http.has_platform_cookie(platform_id)
        }
    }

    pub(crate) fn fetch_xingfuli_benchmark_by_url(
        &self,
        url: &str,
    ) -> Result<Option<crate::models::BenchmarkInfo>, HttpError> {
        self.xingfuli.fetch_benchmark_by_url(url)
    }

    pub(crate) fn fetch_xingfuli_benchmark(
        &self,
        city_code: &str,
        keyword: &str,
    ) -> Result<Option<crate::models::BenchmarkInfo>, HttpError> {
        self.xingfuli.fetch_benchmark(city_code, keyword)
    }

    pub fn set_platform_cookie(&self, platform_id: &str, cookie: &str) {
        if platform_id == "beike" {
            self.beike.set_cookie(cookie);
        } else {
            self.http.set_platform_cookie(platform_id, cookie);
        }
    }

    pub(crate) fn load_platform_cookies(&self, map: &HashMap<String, String>) {
        self.beike
            .set_cookie(map.get("beike").map_or("", String::as_str));
        let mut others = map.clone();
        others.remove("beike");
        self.http.load_platform_cookies(&others);
    }

    pub(crate) fn platform_cookie_meta(&self, platform_id: &str) -> (bool, String, usize) {
        if platform_id == "beike" {
            self.beike.cookie_meta()
        } else {
            self.http.platform_cookie_meta(platform_id)
        }
    }

    pub(crate) fn beike_session_mode(&self) -> &'static str {
        self.beike.session_mode()
    }

    pub(crate) fn discover_district_hot_communities(
        &self,
        city_code: &str,
        district: &str,
        limit: usize,
    ) -> Result<Vec<Value>, HttpError> {
        self.fang
            .discover_district_hot_communities(city_code, district, limit)
    }

    pub(crate) fn search_fang_communities(
        &self,
        city_code: &str,
        keyword: &str,
    ) -> Result<Vec<Value>, HttpError> {
        self.fang.search_communities(city_code, keyword)
    }

    pub(crate) fn fetch_market_price_history(
        &self,
        city_code: &str,
        districts: &[String],
    ) -> Result<Vec<MarketPriceSeries>, HttpError> {
        self.fang.fetch_market_price_history(city_code, districts)
    }

    pub(crate) fn fetch_lianjia_supply_info(
        &self,
        city: Option<&CityInfo>,
        keyword: &str,
    ) -> Option<LianjiaSupplyInfo> {
        self.lianjia.fetch_supply_info(city, keyword)
    }

    pub(crate) fn reset_collector_breaker(&self, src_id: &str) {
        match src_id {
            "fang" => self.fang.reset_breakers(),
            "xingfuli" => self.xingfuli.reset_breakers(),
            "917fc" => self.fc917.reset_breakers(),
            "5i5j" => self.wiwj.reset_breakers(),
            "beike" => self.beike.reset_breakers(),
            "anjuke" => self.anjuke.reset_breakers(),
            "wuba" => self.wuba.reset_breakers(),
            _ => {}
        }
    }

    pub(crate) fn reset_all_breakers(&self, clear_stats: bool) {
        self.fang.reset_breakers();
        self.xingfuli.reset_breakers();
        self.fc917.reset_breakers();
        self.wiwj.reset_breakers();
        self.beike.reset_breakers();
        self.anjuke.reset_breakers();
        self.wuba.reset_breakers();
        self.telemetry.reset_all(clear_stats);
    }

    pub(crate) fn catalog(&self, cfg: &SourceConfig) -> Vec<Value> {
        let mut items: Vec<Value> = SOURCE_SPECS
            .iter()
            .map(|spec| {
                let id = spec.id;
                let snap = self.telemetry.get_entry_snapshot(id);
                let (cookie_configured, cookie_preview, cookie_len) = self.platform_cookie_meta(id);
                let collector_open = match id {
                    "fang" => self.fang.is_mobile_blocked(),
                    "xingfuli" => self.xingfuli.is_blocked(),
                    "917fc" => self.fc917.is_blocked(),
                    "5i5j" => self.wiwj.is_blocked(),
                    "beike" => self.beike.is_blocked(),
                    "anjuke" => self.anjuke.is_blocked(),
                    "wuba" => self.wuba.is_blocked(),
                    _ => false,
                };
                let partial_degraded = (id == "fang" && self.fang.is_zu_pc_blocked())
                    || (id == "anjuke"
                        && (self.anjuke.is_sale_blocked() ^ self.anjuke.is_rent_blocked()))
                    || (id == "wuba"
                        && (self.wuba.is_sale_blocked() ^ self.wuba.is_rent_blocked()));
                let effective_health: Option<HealthState> = match snap.state {
                    HealthState::NeedsCookie => Some(HealthState::NeedsCookie),
                    HealthState::CircuitOpen => Some(HealthState::CircuitOpen),
                    HealthState::HalfOpen => Some(HealthState::HalfOpen),
                    _ if collector_open => Some(HealthState::CircuitOpen),
                    HealthState::Degraded => Some(HealthState::Degraded),
                    HealthState::Healthy if partial_degraded => Some(HealthState::Degraded),
                    HealthState::Healthy => None,
                };
                let health = effective_health.map_or("ready", |s| s.as_str());
                let health_note = match effective_health {
                    Some(HealthState::NeedsCookie) => {
                        if !cookie_configured {
                            "平台要求登录，请在「数据源与 Cookie」中配置有效会话".to_string()
                        } else {
                            "已配置的 Cookie 可能已过期，请在浏览器重新登录后更新".to_string()
                        }
                    }
                    Some(HealthState::CircuitOpen) => {
                        if snap.cooldown_remaining_secs > 0 {
                            format!(
                                "{}（剩余约 {} 分钟自动试探恢复，或可手动重置）",
                                if snap.breaker_reason.is_empty() {
                                    "已触发熔断"
                                } else {
                                    snap.breaker_reason.as_str()
                                },
                                (snap.cooldown_remaining_secs + 59) / 60
                            )
                        } else if !snap.breaker_reason.is_empty() {
                            snap.breaker_reason
                        } else {
                            "已熔断，点击重置可恢复".to_string()
                        }
                    }
                    Some(HealthState::HalfOpen) => {
                        "熔断冷却已结束，下次采集将自动单次试探恢复".to_string()
                    }
                    Some(HealthState::Degraded) => {
                        if !snap.breaker_reason.is_empty() {
                            snap.breaker_reason
                        } else if id == "fang" && self.fang.is_zu_pc_blocked() {
                            "PC租房已自动切换移动端降级采集".to_string()
                        } else {
                            "近期出现部分请求异常".to_string()
                        }
                    }
                    Some(HealthState::Healthy) | None => spec.default_note.to_string(),
                };

                json!({
                    "id": spec.id,
                    "name": spec.name,
                    "short_name": spec.short_name,
                    "tier": spec.tier,
                    "channels": spec.channels,
                    "city_count": count_cities_for_source(id),
                    "enabled": cfg.is_enabled(id),
                    "health": health,
                    "health_note": health_note,
                    "description": spec.description,
                    "cookie_supported": spec.cookie_supported,
                    "cookie_required": false,
                    "cookie_configured": cookie_configured,
                    "cookie_preview": cookie_preview,
                    "cookie_len": cookie_len,
                    "login_url": spec.login_url,
                    "telemetry": snap.json,
                })
            })
            .collect();

        items.sort_by_key(|v| {
            let id = v.get("id").and_then(|s| s.as_str()).unwrap_or("");
            cfg.priority.iter().position(|p| p == id).unwrap_or(99)
        });
        items
    }

    fn effective_strategy(&self, global: &SourceConfig, comm_pref: &str) -> String {
        let p = comm_pref.trim();
        if !p.is_empty() && is_valid_strategy(p) {
            p.to_string()
        } else {
            global.strategy.clone()
        }
    }

    pub fn plan_sources(
        &self,
        cfg: &SourceConfig,
        strategy: &str,
        city_info: Option<&CityInfo>,
    ) -> SourcePlan {
        let supports_city = |src: &str| -> bool {
            match city_info {
                Some(ci) => ci.supports_source(src),
                None => matches!(src, "fang" | "xingfuli" | "anjuke" | "wuba"),
            }
        };
        let ordered_enabled: Vec<String> = cfg
            .priority
            .iter()
            .filter(|s| cfg.is_enabled(s) && supports_city(s))
            .cloned()
            .collect();

        match strategy {
            "core_first" => {
                let mut core: Vec<String> = ordered_enabled
                    .iter()
                    .filter(|s| is_core_source(s))
                    .cloned()
                    .collect();
                let supp: Vec<String> = ordered_enabled
                    .iter()
                    .filter(|s| !is_core_source(s))
                    .cloned()
                    .collect();
                let core_n = core.len();
                core.extend(supp);
                let initial_wave_len = if core_n > 0 { core_n } else { core.len().min(1) };
                SourcePlan {
                    sources: core,
                    initial_wave_len,
                }
            }
            "multi_merge" => {
                let initial_wave_len = ordered_enabled.len();
                SourcePlan {
                    sources: ordered_enabled,
                    initial_wave_len,
                }
            }
            "auto_fallback" => {
                let initial_wave_len = ordered_enabled.len().min(1);
                SourcePlan {
                    sources: ordered_enabled,
                    initial_wave_len,
                }
            }
            explicit if is_known_source(explicit) && supports_city(explicit) => SourcePlan {
                sources: vec![explicit.to_string()],
                initial_wave_len: 1,
            },
            _ => {
                let initial_wave_len = ordered_enabled.len().min(1);
                SourcePlan {
                    sources: ordered_enabled,
                    initial_wave_len,
                }
            }
        }
    }

    pub(crate) fn search_communities(
        &self,
        city_info: &CityInfo,
        keyword: &str,
        source_filter: Option<&str>,
        global_cfg: &SourceConfig,
    ) -> (Vec<Value>, Vec<String>) {
        let sf = source_filter.unwrap_or("auto").trim();
        let sources_to_try: Vec<String> = match sf {
            s if is_known_source(s) => vec![s.to_string()],
            _ => global_cfg
                .priority
                .iter()
                .filter(|s| global_cfg.is_enabled(s) && city_info.supports_source(s))
                .cloned()
                .collect(),
        };

        let mut merged: Vec<Value> = Vec::new();
        let mut seen_keys: HashSet<(String, String)> = HashSet::new();
        let mut sources_queried: Vec<String> = Vec::new();

        for src_id in sources_to_try {
            match self.telemetry.can_attempt(&src_id) {
                Err(_) => continue,
                Ok(true) => self.reset_collector_breaker(&src_id),
                Ok(false) => {}
            }
            let t0 = Instant::now();
            let items_res = match src_id.as_str() {
                "fang" => self
                    .fang
                    .search_communities(&city_info.fang_code, keyword)
                    .map(|list| tag_search_results(list, "fang", None)),
                "xingfuli" => self.xingfuli.search_communities(&city_info.fang_code, keyword),
                "917fc" => match city_info.fc917_code.as_deref() {
                    Some(code) => self
                        .fc917
                        .search_communities(code, keyword)
                        .map(|list| tag_search_results(list, "917fc", Some(keyword))),
                    None => continue,
                },
                "5i5j" => match city_info.code_5i5j.as_deref() {
                    Some(code) => self
                        .wiwj
                        .search_communities(code, keyword)
                        .map(|list| tag_search_results(list, "5i5j", Some(keyword))),
                    None => continue,
                },
                "beike" => self.beike.search_communities(city_info, keyword),
                "anjuke" => self
                    .anjuke
                    .search_communities(city_info.effective_anjuke_code(), keyword)
                    .map(|list| tag_search_results(list, "anjuke", Some(keyword))),
                "wuba" => self.wuba.search_communities(&city_info.fang_code, keyword),
                _ => continue,
            };
            let ms = t0.elapsed().as_millis() as u64;

            sources_queried.push(src_id.clone());
            match items_res {
                Ok(items) => {
                    self.telemetry.record_success(&src_id, items.len(), ms);
                    for item in items {
                        let name = item
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        if name.is_empty() {
                            continue;
                        }
                        let norm = norm_name(&name);
                        let dedup_k = if sf == "all" || sf == "multi_merge" {
                            (norm, src_id.clone())
                        } else {
                            (norm, String::new())
                        };
                        if seen_keys.insert(dedup_k) {
                            merged.push(item);
                        }
                    }
                    if sf == "auto" && merged.len() >= 4 {
                        break;
                    }
                }
                Err(e) => {
                    self.telemetry.record_error(&src_id, &e, ms);
                }
            }
        }

        (merged, sources_queried)
    }
}
