use crate::analytics::round_digits;
use crate::config::{now_iso, RENT_SHARED_KEYWORDS, SALE_EXCLUDE_TITLE_KEYWORDS};
use crate::http_client::{HttpError, PoliteHttpClient};
use crate::models::{BenchmarkInfo, ListingRecord};
use crate::parse_util::{
    abs_url, clean_text, elem_text, extract_balanced_json_after, json_id, parse_float,
    percent_encode_utf8, pick_best_candidate, sel, RE_AREA, RE_ROOMS,
};
use regex::Regex;
use scraper::Html;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};

static RE_COMM_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/community/(\d+)/").unwrap());
static RE_COMM_PRICE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d{3,6})\s*元/㎡").unwrap());
static RE_COMM_YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d{4})\s*建").unwrap());
static RE_COMM_SALE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+)\s*套在售").unwrap());
static RE_ORIENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[东西南北]{1,4}$").unwrap());
static RE_SALE_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/(?:sale|ershoufang)/([A-Za-z]?\d+)(?:x\.shtml|/)").unwrap());
static RE_ALT_COMM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.+?)(?:\d+\s*(?:室|厅|卫|㎡|m²)|\d+(?:\.\d+)?万)").unwrap());

pub fn parse_58_anjuke_sale_page(
    html: &str,
    source_tag: &str,
    id_prefix: &str,
    base_host: &str,
) -> Vec<ListingRecord> {
    if html.contains("没有找到符合条件") || html.contains("暂无符合条件的房源") {
        return Vec::new();
    }
    let main_html = match html.find("为您推荐") {
        Some(pos) => &html[..pos],
        None => html,
    };

    let doc = Html::parse_document(main_html);
    let origin = format!("https://{base_host}");
    let now = now_iso();
    let mut seen = HashSet::new();
    let mut records = Vec::new();

    for li in doc.select(sel!("li.item-wrap")) {
        let Some(a) = li.select(sel!("a[href]")).next() else {
            continue;
        };
        let href = a.value().attr("href").unwrap_or("").trim();
        if !(href.starts_with("http://") || href.starts_with("https://") || href.starts_with('/')) {
            continue;
        }
        let url = abs_url(href, &origin);
        if !url.contains("/sale/") && !url.contains("/ershoufang/") {
            continue;
        }
        let raw_id = RE_SALE_ID
            .captures(&url)
            .map(|c| c[1].to_string())
            .unwrap_or_else(|| url.clone());
        let lid = format!("{id_prefix}{raw_id}");
        if !seen.insert(lid.clone()) {
            continue;
        }

        let title = li
            .select(sel!("span.content-title"))
            .next()
            .map(|e| elem_text(e, ""))
            .unwrap_or_default();
        if title.is_empty() {
            continue;
        }

        let alt_text = li
            .select(sel!("img[alt]"))
            .next()
            .and_then(|e| e.value().attr("alt"))
            .map(clean_text)
            .unwrap_or_default();
        let community_label = RE_ALT_COMM
            .captures(&alt_text)
            .map(|c| c[1].trim().to_string())
            .filter(|s| !s.is_empty() && s.chars().count() <= 30)
            .unwrap_or_default();

        let excluded_reason = if SALE_EXCLUDE_TITLE_KEYWORDS
            .iter()
            .any(|k| title.contains(k) || alt_text.contains(k))
        {
            "foreclosure".to_string()
        } else {
            String::new()
        };

        let mut rooms = String::new();
        let mut area_sqm: Option<f64> = None;
        let mut orientation = String::new();
        for d in li.select(sel!("div.desc-wrap-community span.content-desc")) {
            let part = elem_text(d, "");
            if part.is_empty() {
                continue;
            }
            if area_sqm.is_none() && (part.contains('㎡') || part.contains("m²") || part.contains('平')) {
                area_sqm = RE_AREA
                    .captures(&part)
                    .and_then(|c| c[1].parse::<f64>().ok());
            } else if rooms.is_empty() && RE_ROOMS.is_match(&part) {
                rooms = part;
            } else if orientation.is_empty() && RE_ORIENT.is_match(&part) {
                orientation = part;
            }
        }
        if area_sqm.is_none() {
            area_sqm = RE_AREA
                .captures(&alt_text)
                .or_else(|| RE_AREA.captures(&title))
                .and_then(|c| c[1].parse::<f64>().ok());
        }
        if rooms.is_empty() {
            if let Some(c) = RE_ROOMS.captures(&alt_text).or_else(|| RE_ROOMS.captures(&title)) {
                rooms = c[1].to_string();
            }
        }

        let total_price_wan = li
            .select(sel!("span.content-price"))
            .next()
            .and_then(|e| parse_float(&elem_text(e, "")));
        let mut unit_price_sqm = li
            .select(sel!("span.house-avg-price"))
            .next()
            .and_then(|e| parse_float(&elem_text(e, "")));
        if unit_price_sqm.is_none() {
            if let (Some(tp), Some(ar)) = (total_price_wan, area_sqm) {
                if ar > 0.0 {
                    unit_price_sqm = Some(round_digits((tp * 10000.0) / ar, 1));
                }
            }
        }

        if total_price_wan.is_none() && unit_price_sqm.is_none() {
            continue;
        }

        records.push(ListingRecord {
            listing_type: "sale".to_string(),
            source: source_tag.to_string(),
            source_listing_id: lid,
            title,
            community_label,
            area_sqm,
            total_price_wan,
            unit_price_sqm,
            rooms,
            orientation,
            excluded_reason,
            url,
            captured_at: now.clone(),
            ..Default::default()
        });
    }
    records
}

pub fn parse_anjuke_rent_page(html: &str, city_code: &str) -> Vec<ListingRecord> {
    parse_anjuke_rent_page_with_source(
        html,
        city_code,
        ANJUKE_SPEC.rent_source_tag,
        ANJUKE_SPEC.rent_id_prefix,
        ANJUKE_SPEC.base_host,
    )
}

fn parse_anjuke_rent_page_with_source(
    html: &str,
    city_code: &str,
    source_tag: &str,
    id_prefix: &str,
    base_host: &str,
) -> Vec<ListingRecord> {
    let Some(json_str) = extract_balanced_json_after(html, "window.SSR_DATA") else {
        return Vec::new();
    };
    let Ok(root) = serde_json::from_str::<Value>(json_str) else {
        return Vec::new();
    };
    let Some(infolist) = root
        .get("listData")
        .and_then(|l| l.get("data"))
        .and_then(|d| d.get("infolist"))
        .and_then(|arr| arr.as_array())
    else {
        return Vec::new();
    };

    let now = now_iso();
    let mut seen = HashSet::new();
    let mut records = Vec::new();

    for item in infolist {
        let Some(id_str) = json_id(item, "houseId").or_else(|| json_id(item, "infoId")) else {
            continue;
        };
        let lid = format!("{id_prefix}{id_str}");
        if !seen.insert(lid.clone()) {
            continue;
        }

        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .map(clean_text)
            .unwrap_or_default();
        let sub_title = item
            .get("subTitle")
            .and_then(|v| v.as_str())
            .map(clean_text)
            .unwrap_or_default();

        let unit = item.get("unit").and_then(|v| v.as_str()).unwrap_or("元/月");
        if !unit.contains("月") && !unit.is_empty() {
            continue;
        }
        let monthly_rent = item.get("price").and_then(|v| match v {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => parse_float(s),
            _ => None,
        });

        let mut rooms = String::new();
        let mut area_sqm: Option<f64> = None;
        let mut orientation = String::new();
        let mut remaining: Vec<String> = Vec::new();

        for part_raw in sub_title.split(['·', '|', '•']) {
            let part = part_raw.trim();
            if part.is_empty() {
                continue;
            }
            if area_sqm.is_none() && (part.contains('㎡') || part.contains("m²") || part.contains('平')) {
                area_sqm = RE_AREA
                    .captures(part)
                    .and_then(|c| c[1].parse::<f64>().ok());
            } else if rooms.is_empty() && RE_ROOMS.is_match(part) {
                rooms = part.to_string();
            } else if orientation.is_empty() && RE_ORIENT.is_match(part) {
                orientation = part.to_string();
            } else {
                remaining.push(part.to_string());
            }
        }
        if area_sqm.is_none() {
            area_sqm = RE_AREA
                .captures(&title)
                .and_then(|c| c[1].parse::<f64>().ok());
        }

        let community_label = remaining.first().cloned().unwrap_or_default();

        let rent_per_sqm_month = match (monthly_rent, area_sqm) {
            (Some(mr), Some(ar)) if ar > 0.0 => Some(round_digits(mr / ar, 2)),
            _ => None,
        };

        let is_shared = RENT_SHARED_KEYWORDS
            .iter()
            .any(|k| title.contains(k) || sub_title.contains(k));
        let rent_mode = if is_shared {
            "合租".to_string()
        } else {
            "整租".to_string()
        };
        let excluded_reason = if is_shared {
            "shared_rent".to_string()
        } else {
            String::new()
        };

        let url = format!("https://{base_host}/{city_code}/rent/{id_str}-3/");

        records.push(ListingRecord {
            listing_type: "rent".to_string(),
            source: source_tag.to_string(),
            source_listing_id: lid,
            title,
            community_label,
            area_sqm,
            monthly_rent,
            rent_per_sqm_month,
            rooms,
            orientation,
            rent_mode,
            excluded_reason,
            url,
            captured_at: now.clone(),
            ..Default::default()
        });
    }

    records
}

pub(crate) struct Five8SiteSpec {
    site_id: &'static str,
    source_label: &'static str,
    base_host: &'static str,
    sale_path: &'static str,
    rent_path: &'static str,
    community_path: &'static str,
    sale_source_tag: &'static str,
    sale_id_prefix: &'static str,
    rent_source_tag: &'static str,
    rent_id_prefix: &'static str,
}

pub(crate) static ANJUKE_SPEC: Five8SiteSpec = Five8SiteSpec {
    site_id: "anjuke",
    source_label: "安居客",
    base_host: "m.anjuke.com",
    sale_path: "sale",
    rent_path: "rent",
    community_path: "community",
    sale_source_tag: "anjuke_esf",
    sale_id_prefix: "ajk_s_",
    rent_source_tag: "anjuke_zu",
    rent_id_prefix: "ajk_",
};

pub(crate) static WUBA_SPEC: Five8SiteSpec = Five8SiteSpec {
    site_id: "wuba",
    source_label: "58同城",
    base_host: "m.58.com",
    sale_path: "ershoufang",
    rent_path: "zufang",
    community_path: "xiaoqu",
    sale_source_tag: "wuba_esf",
    sale_id_prefix: "wuba_s_",
    rent_source_tag: "wuba_zu",
    rent_id_prefix: "wuba_r_",
};

pub fn parse_anjuke_community_page(html: &str) -> Vec<Value> {
    parse_58_family_community_page(html, &ANJUKE_SPEC)
}

fn parse_58_family_community_page(html: &str, spec: &Five8SiteSpec) -> Vec<Value> {
    let doc = Html::parse_document(html);
    let origin = format!("https://{}", spec.base_host);

    let mut out = Vec::new();
    let mut seen_ids = HashSet::new();

    for card in doc.select(sel!("a.c-li-item[href*='/community/']")) {
        let href = card.value().attr("href").unwrap_or("");
        let cid = RE_COMM_ID
            .captures(href)
            .map(|c| c[1].to_string())
            .unwrap_or_default();
        if cid.is_empty() || !seen_ids.insert(cid.clone()) {
            continue;
        }
        let url = abs_url(href, &origin);

        let full_text = elem_text(card, " ");
        let name = card
            .select(sel!("img[alt]"))
            .next()
            .and_then(|img| img.value().attr("alt"))
            .map(clean_text)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                full_text
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_string()
            });
        if name.is_empty() {
            continue;
        }

        let benchmark_price = RE_COMM_PRICE
            .captures(&full_text)
            .and_then(|c| c[1].parse::<f64>().ok());
        let build_year = RE_COMM_YEAR
            .captures(&full_text)
            .map(|c| c[1].to_string())
            .unwrap_or_default();
        let esf_count = RE_COMM_SALE
            .captures(&full_text)
            .and_then(|c| c[1].parse::<usize>().ok())
            .unwrap_or(0);

        let tokens: Vec<&str> = full_text.split_whitespace().collect();
        let district = tokens.get(1).copied().unwrap_or("").to_string();
        let bizcircle = tokens.get(2).copied().unwrap_or("").to_string();

        out.push(json!({
            "source": spec.site_id,
            "source_label": spec.source_label,
            "id": cid,
            "name": name,
            "district": district,
            "bizcircle": bizcircle,
            "build_year": build_year,
            "esf_count": esf_count,
            "esf_hint": if esf_count > 0 { format!("在售{esf_count}套") } else { String::new() },
            "benchmark_price_sqm": benchmark_price,
            "benchmark_mom_pct": Value::Null,
            "url": url,
        }));
    }
    out
}

pub(crate) struct Five8FamilyCollector {
    http: Arc<PoliteHttpClient>,
    spec: &'static Five8SiteSpec,
    sale_blocked: AtomicBool,
    rent_blocked: AtomicBool,
}

impl Five8FamilyCollector {
    pub(crate) fn new(http: Arc<PoliteHttpClient>, spec: &'static Five8SiteSpec) -> Self {
        Self {
            http,
            spec,
            sale_blocked: AtomicBool::new(false),
            rent_blocked: AtomicBool::new(false),
        }
    }

    pub(crate) fn is_blocked(&self) -> bool {
        self.sale_blocked.load(Ordering::Relaxed) && self.rent_blocked.load(Ordering::Relaxed)
    }

    pub(crate) fn is_sale_blocked(&self) -> bool {
        self.sale_blocked.load(Ordering::Relaxed)
    }

    pub(crate) fn is_rent_blocked(&self) -> bool {
        self.rent_blocked.load(Ordering::Relaxed)
    }

    pub(crate) fn reset_breakers(&self) {
        self.sale_blocked.store(false, Ordering::Relaxed);
        self.rent_blocked.store(false, Ordering::Relaxed);
    }

    pub(crate) fn fetch_sale_listings(
        &self,
        city_code: &str,
        search_keyword: &str,
    ) -> Result<(Vec<ListingRecord>, Value), HttpError> {
        let source = format!("{}/{}", self.spec.base_host, self.spec.sale_path);
        if self.is_sale_blocked() {
            return Err(HttpError::Blocked(format!("{source} circuit breaker open").into()));
        }
        let kw_q = percent_encode_utf8(search_keyword.trim());
        let url = format!(
            "https://{}/{city_code}/{}/?q={kw_q}",
            self.spec.base_host, self.spec.sale_path
        );
        match self.http.get(&url, true) {
            Ok(resp) => {
                let items = parse_58_anjuke_sale_page(
                    &resp.text,
                    self.spec.sale_source_tag,
                    self.spec.sale_id_prefix,
                    self.spec.base_host,
                );
                let meta = json!({
                    "source": source,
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

    pub(crate) fn fetch_rent_listings(
        &self,
        city_code: &str,
        search_keyword: &str,
    ) -> Result<(Vec<ListingRecord>, Value), HttpError> {
        let source = format!("{}/{}", self.spec.base_host, self.spec.rent_path);
        if self.is_rent_blocked() {
            return Err(HttpError::Blocked(format!("{source} circuit breaker open").into()));
        }
        let kw_q = percent_encode_utf8(search_keyword.trim());
        let url = format!(
            "https://{}/{city_code}/{}/?q={kw_q}",
            self.spec.base_host, self.spec.rent_path
        );
        match self.http.get(&url, true) {
            Ok(resp) => {
                let items = parse_anjuke_rent_page_with_source(
                    &resp.text,
                    city_code,
                    self.spec.rent_source_tag,
                    self.spec.rent_id_prefix,
                    self.spec.base_host,
                );
                let meta = json!({
                    "source": source,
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

    pub(crate) fn search_communities(
        &self,
        city_code: &str,
        keyword: &str,
    ) -> Result<Vec<Value>, HttpError> {
        let source = format!("{}/{}", self.spec.base_host, self.spec.community_path);
        if self.is_rent_blocked() {
            return Err(HttpError::Blocked(format!("{source} circuit breaker open").into()));
        }
        let url = format!(
            "https://{}/{city_code}/{}/?q={}",
            self.spec.base_host,
            self.spec.community_path,
            percent_encode_utf8(keyword.trim())
        );
        match self.http.get(&url, true) {
            Ok(resp) => Ok(parse_58_family_community_page(&resp.text, self.spec)),
            Err(HttpError::Blocked(msg)) => {
                self.rent_blocked.store(true, Ordering::Relaxed);
                Err(HttpError::Blocked(msg))
            }
            Err(e) => Err(e),
        }
    }

    pub(crate) fn fetch_benchmark(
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
            source: self.spec.site_id.to_string(),
            ..Default::default()
        }))
    }
}
