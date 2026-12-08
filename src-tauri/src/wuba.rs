use crate::anjuke::{
    parse_58_anjuke_sale_page, parse_anjuke_community_page, parse_anjuke_rent_page_with_source,
};
use crate::http_client::{HttpError, PoliteHttpClient};
use crate::models::{BenchmarkInfo, ListingRecord};
use crate::parse_util::{percent_encode_utf8, pick_best_candidate};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub(crate) struct WubaCollector {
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
        let Some(top) = pick_best_candidate(
            &items,
            |it| it.get("name").and_then(|v| v.as_str()).unwrap_or(""),
            keyword,
            true,
        ) else {
            return Ok(None);
        };
        Ok(Some(BenchmarkInfo {
            community_name: top.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            district: top.get("district").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            bizcircle: top.get("bizcircle").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            build_year: top.get("build_year").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            benchmark_price_sqm: top.get("benchmark_price_sqm").and_then(|v| v.as_f64()),
            source_url: top.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            source: "wuba".to_string(),
            ..Default::default()
        }))
    }
}
