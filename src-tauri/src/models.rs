use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub(crate) const DISCOVERY_SUFFIXES: &[&str] = &[
    "公寓小区", "商住小区", "住宅小区", "商住楼", "公寓", "小区", "SOHO", "soho", "住宅", "花园",
];

pub fn canonical_source_id(raw_source: &str) -> &'static str {
    if raw_source.starts_with("fang") {
        "fang"
    } else if raw_source.starts_with("xingfuli") {
        "xingfuli"
    } else if raw_source.starts_with("917fc") {
        "917fc"
    } else if raw_source.starts_with("5i5j") {
        "5i5j"
    } else if raw_source.starts_with("beike") {
        "beike"
    } else if raw_source.starts_with("anjuke") {
        "anjuke"
    } else if raw_source.starts_with("wuba") {
        "wuba"
    } else if raw_source.starts_with("lianjia") {
        "lianjia_beike"
    } else {
        "other"
    }
}

pub fn source_display_name(id: &str) -> &'static str {
    match id {
        "fang" | "fang_esf" | "fang_zu" | "fang_zf" => "房天下",
        "xingfuli" | "xingfuli_esf" | "xingfuli_zu" => "幸福里",
        "917fc" | "917fc_esf" | "917fc_zu" => "917房产网",
        "5i5j" | "5i5j_esf" | "5i5j_zu" => "我爱我家",
        "beike" | "beike_esf" | "beike_zu" => "贝壳找房",
        "anjuke" | "anjuke_esf" | "anjuke_zu" => "安居客",
        "wuba" | "wuba_esf" | "wuba_zu" => "58同城",
        "lianjia" => "链家",
        "lianjia+beike" | "lianjia_beike" => "链家/贝壳",
        _ => "其他来源",
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CostParams {
    pub sale_discount_pct: f64,
    pub vacancy_months: f64,
    pub annual_holding_cost_sqm: f64,
    pub tx_cost_pct: f64,
}

pub fn default_cost_params(property_segment: &str) -> CostParams {
    if property_segment == "apartment" {
        CostParams {
            sale_discount_pct: 8.0,
            vacancy_months: 1.0,
            annual_holding_cost_sqm: 24.0,
            tx_cost_pct: 6.0,
        }
    } else {
        CostParams {
            sale_discount_pct: 5.0,
            vacancy_months: 0.5,
            annual_holding_cost_sqm: 12.0,
            tx_cost_pct: 3.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Community {
    pub id: Option<i64>,
    pub display_name: String,
    pub province: String,
    pub city: String,
    pub city_code: String,
    pub district: String,
    pub search_keyword: String,
    #[serde(default)]
    pub fang_newcode: String,
    #[serde(default)]
    pub source_preference: String,
    #[serde(default)]
    pub match_keywords: Vec<String>,
    #[serde(default)]
    pub exclude_keywords: Vec<String>,
    #[serde(default = "default_segment")]
    pub property_segment: String,
    pub min_area: Option<f64>,
    pub max_area: Option<f64>,
    #[serde(default)]
    pub room_counts: Vec<i32>,
    #[serde(default)]
    pub title_include_keywords: Vec<String>,
    #[serde(default)]
    pub title_exclude_keywords: Vec<String>,
    #[serde(default = "default_true")]
    pub dedup_similar: bool,
    #[serde(default = "default_sale_discount")]
    pub sale_discount_pct: f64,
    #[serde(default = "default_vacancy")]
    pub vacancy_months: f64,
    #[serde(default = "default_holding")]
    pub annual_holding_cost_sqm: f64,
    #[serde(default = "default_tx")]
    pub tx_cost_pct: f64,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub latitude: Option<f64>,
    #[serde(default)]
    pub longitude: Option<f64>,
    #[serde(default)]
    pub geo_source: String,
    #[serde(default)]
    pub geo_address: String,
    #[serde(default)]
    pub geo_bizcircle: String,
    #[serde(default)]
    pub geo_updated_at: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

fn default_segment() -> String {
    "all".to_string()
}
fn default_true() -> bool {
    true
}
fn default_sale_discount() -> f64 {
    5.0
}
fn default_vacancy() -> f64 {
    0.5
}
fn default_holding() -> f64 {
    12.0
}
fn default_tx() -> f64 {
    3.0
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ListingRecord {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub community_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_date: Option<String>,
    pub listing_type: String,
    pub source: String,
    pub source_listing_id: String,
    pub title: String,
    pub community_label: String,
    pub area_sqm: Option<f64>,
    pub total_price_wan: Option<f64>,
    pub unit_price_sqm: Option<f64>,
    pub monthly_rent: Option<f64>,
    pub rent_per_sqm_month: Option<f64>,
    #[serde(default)]
    pub rooms: String,
    #[serde(default)]
    pub orientation: String,
    #[serde(default)]
    pub rent_mode: String,
    #[serde(default)]
    pub is_outlier: bool,
    #[serde(default)]
    pub excluded_reason: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub captured_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BenchmarkInfo {
    pub fang_newcode: String,
    pub community_name: String,
    pub district: String,
    pub bizcircle: String,
    pub address: String,
    pub build_year: String,
    pub property_type: String,
    pub total_households: String,
    pub property_fee: String,
    #[serde(default)]
    pub property_rights: String,
    #[serde(default)]
    pub plot_ratio: String,
    pub benchmark_price_sqm: Option<f64>,
    pub benchmark_mom_pct: Option<f64>,
    pub weekly_price_sqm: Option<f64>,
    pub weekly_wow_pct: Option<f64>,
    pub bizcircle_price_sqm: Option<f64>,
    #[serde(default)]
    pub deal_count_90d: Option<i64>,
    #[serde(default)]
    pub deal_avg_price_sqm: Option<f64>,
    pub heat_level: String,
    pub source_url: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub latitude: Option<f64>,
    #[serde(default)]
    pub longitude: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LianjiaSupplyInfo {
    pub community_id: String,
    pub title: String,
    pub region: String,
    pub sale_count: Option<i64>,
    pub rent_count: Option<i64>,
    pub deal_count: Option<i64>,
    #[serde(default)]
    pub deal_avg_price_sqm: Option<f64>,
    #[serde(default)]
    pub provider: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailySnapshot {
    pub id: Option<i64>,
    pub community_id: i64,
    pub snapshot_date: String,
    pub fetched_at: String,
    pub status: String,
    pub error_message: String,

    pub sale_count_raw: i64,
    pub sale_count_valid: i64,
    pub sale_count_deduped: i64,
    pub sale_unit_median: Option<f64>,
    pub sale_unit_mean_trimmed: Option<f64>,
    pub sale_unit_p25: Option<f64>,
    pub sale_unit_p75: Option<f64>,
    pub sale_total_median_wan: Option<f64>,
    pub sale_area_median: Option<f64>,

    pub fang_benchmark_price: Option<f64>,
    pub fang_benchmark_mom_pct: Option<f64>,
    pub fang_bizcircle_price: Option<f64>,

    pub rent_count_raw: i64,
    pub rent_count_valid: i64,
    pub rent_count_deduped: i64,
    pub rent_unit_median: Option<f64>,
    pub rent_unit_mean_trimmed: Option<f64>,
    pub rent_unit_p25: Option<f64>,
    pub rent_unit_p75: Option<f64>,
    pub rent_monthly_median: Option<f64>,
    pub rent_area_median: Option<f64>,

    pub lj_sale_count: Option<i64>,
    pub lj_rent_count: Option<i64>,
    pub lj_deal_count: Option<i64>,

    pub annual_yield_pct: Option<f64>,
    pub annual_yield_trimmed_pct: Option<f64>,
    pub price_to_monthly_rent: Option<f64>,
    pub payback_years: Option<f64>,
    pub rent_to_sale_ratio_monthly: Option<f64>,

    pub net_annual_yield_pct: Option<f64>,
    pub net_payback_years: Option<f64>,
    pub effective_sale_unit: Option<f64>,
    pub effective_net_rent_annual: Option<f64>,

    pub source_meta: Value,
}

impl DailySnapshot {
    pub fn new_empty(community_id: i64, snapshot_date: String, fetched_at: String) -> Self {
        Self {
            id: None,
            community_id,
            snapshot_date,
            fetched_at,
            status: "ok".to_string(),
            error_message: String::new(),
            sale_count_raw: 0,
            sale_count_valid: 0,
            sale_count_deduped: 0,
            sale_unit_median: None,
            sale_unit_mean_trimmed: None,
            sale_unit_p25: None,
            sale_unit_p75: None,
            sale_total_median_wan: None,
            sale_area_median: None,
            fang_benchmark_price: None,
            fang_benchmark_mom_pct: None,
            fang_bizcircle_price: None,
            rent_count_raw: 0,
            rent_count_valid: 0,
            rent_count_deduped: 0,
            rent_unit_median: None,
            rent_unit_mean_trimmed: None,
            rent_unit_p25: None,
            rent_unit_p75: None,
            rent_monthly_median: None,
            rent_area_median: None,
            lj_sale_count: None,
            lj_rent_count: None,
            lj_deal_count: None,
            annual_yield_pct: None,
            annual_yield_trimmed_pct: None,
            price_to_monthly_rent: None,
            payback_years: None,
            rent_to_sale_ratio_monthly: None,
            net_annual_yield_pct: None,
            net_payback_years: None,
            effective_sale_unit: None,
            effective_net_rent_annual: None,
            source_meta: json!({}),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncRunRecord {
    pub id: i64,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub trigger_type: String,
    pub total_communities: i64,
    pub succeeded: i64,
    pub failed: i64,
    pub status: String,
    pub summary: Value,
}
