use crate::anjuke::{
    parse_58_anjuke_sale_page, parse_anjuke_community_page, parse_anjuke_rent_page_with_source,
};
use crate::fang::percent_encode_utf8;
use crate::http_client::{HttpError, PoliteHttpClient};
use crate::models::{BenchmarkInfo, ListingRecord};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// 58同城移动 (`m.58.com`) supplemental collector.
/// Shares polite 58-group pacing (`PoliteHttpClient` shared gate) and independent circuit breaker.
/// Supports optional user-supplied `wuba` Cookie for higher reliability.
pub struct WubaCollector {
    http: Arc<PoliteHttpClient>,
    sale_blocked: AtomicBool,
    rent_blocked: AtomicBool,
}

impl WubaCollector {
    pub fn new(http: Arc<PoliteHttpClient>) -> Self {
        Self {
            http,
            sale_blocked: AtomicBool::new(false),
            rent_blocked: AtomicBool::new(false),
        }
    }

    pub fn is_blocked(&self) -> bool {
        self.sale_blocked.load(Ordering::Relaxed) && self.rent_blocked.load(Ordering::Relaxed)
    }

    pub fn is_sale_blocked(&self) -> bool {
        self.sale_blocked.load(Ordering::Relaxed)
    }

    pub fn is_rent_blocked(&self) -> bool {
        self.rent_blocked.load(Ordering::Relaxed)
    }

    pub fn reset_breakers(&self) {
        self.sale_blocked.store(false, Ordering::Relaxed);
        self.rent_blocked.store(false, Ordering::Relaxed);
    }

    pub fn fetch_sale_listings(
        &self,
        city_code: &str,
        search_keyword: &str,
    ) -> Result<(Vec<ListingRecord>, Value), HttpError> {
        if self.is_sale_blocked() {
            return Err(HttpError::Blocked("m.58.com/ershoufang circuit breaker open".into()));
        }
        let kw_q = percent_encode_utf8(search_keyword.trim());
        let url = format!("https://m.58.com/{city_code}/ershoufang/?q={kw_q}");
        match self.http.get(&url, true) {
            Ok(resp) => {
                let items = parse_58_anjuke_sale_page(&resp.text, "wuba_esf", "wuba_s_", "m.58.com");
                let meta = json!({
                    "source": "m.58.com/ershoufang",
                    "url": url,
                    "unique_fetched": items.len(),
                });
                Ok((items, meta))
            }
            Err(HttpError::Blocked(msg)) => {
                self.sale_blocked.store(true, Ordering::Relaxed);
                Err(HttpError::Blocked(msg))
            }
            Err(e) => Err(e),
        }
    }

    pub fn fetch_rent_listings(
        &self,
        city_code: &str,
        search_keyword: &str,
    ) -> Result<(Vec<ListingRecord>, Value), HttpError> {
        if self.is_rent_blocked() {
            return Err(HttpError::Blocked("m.58.com/zufang circuit breaker open".into()));
        }
        let kw_q = percent_encode_utf8(search_keyword.trim());
        let url = format!("https://m.58.com/{city_code}/zufang/?q={kw_q}");
        match self.http.get(&url, true) {
            Ok(resp) => {
                let items = parse_anjuke_rent_page_with_source(
                    &resp.text,
                    city_code,
                    "wuba_zu",
                    "wuba_r_",
                    "m.58.com",
                );
                let meta = json!({
                    "source": "m.58.com/zufang",
                    "url": url,
                    "unique_fetched": items.len(),
                });
                Ok((items, meta))
            }
            Err(HttpError::Blocked(msg)) => {
                self.rent_blocked.store(true, Ordering::Relaxed);
                Err(HttpError::Blocked(msg))
            }
            Err(e) => Err(e),
        }
    }

    pub fn search_communities(
        &self,
        city_code: &str,
        keyword: &str,
    ) -> Result<Vec<Value>, HttpError> {
        if self.is_rent_blocked() {
            return Err(HttpError::Blocked("m.58.com/xiaoqu circuit breaker open".into()));
        }
        let url = format!(
            "https://m.58.com/{city_code}/xiaoqu/?q={}",
            percent_encode_utf8(keyword.trim())
        );
        match self.http.get(&url, true) {
            Ok(resp) => {
                let mut items = parse_anjuke_community_page(&resp.text);
                for it in &mut items {
                    if let Some(o) = it.as_object_mut() {
                        o.insert("source".into(), json!("wuba"));
                        o.insert("source_label".into(), json!("58同城"));
                    }
                }
                Ok(items)
            }
            Err(HttpError::Blocked(msg)) => {
                self.rent_blocked.store(true, Ordering::Relaxed);
                Err(HttpError::Blocked(msg))
            }
            Err(e) => Err(e),
        }
    }

    pub fn fetch_benchmark(
        &self,
        city_code: &str,
        keyword: &str,
    ) -> Result<Option<BenchmarkInfo>, HttpError> {
        let items = self.search_communities(city_code, keyword)?;
        let kw_norm = keyword.trim().replace(['·', ' '], "").to_lowercase();
        let best = items
            .iter()
            .find(|it| {
                let n = it
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .replace(['·', ' '], "")
                    .to_lowercase();
                !n.is_empty() && !n.contains("别墅") && (n == kw_norm || n.contains(&kw_norm))
            })
            .or_else(|| items.first());

        let Some(top) = best else {
            return Ok(None);
        };
        Ok(Some(BenchmarkInfo {
            fang_newcode: String::new(),
            community_name: top.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            district: top.get("district").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            bizcircle: top.get("bizcircle").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            address: String::new(),
            build_year: top.get("build_year").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            property_type: String::new(),
            total_households: String::new(),
            property_fee: String::new(),
            benchmark_price_sqm: top.get("benchmark_price_sqm").and_then(|v| v.as_f64()),
            benchmark_mom_pct: None,
            weekly_price_sqm: None,
            weekly_wow_pct: None,
            bizcircle_price_sqm: None,
            heat_level: String::new(),
            source_url: top.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            source: "wuba".to_string(),
        }))
    }
}
