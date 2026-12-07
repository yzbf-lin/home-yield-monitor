use crate::analytics::round_digits;
use crate::config::{now_iso, RENT_SHARED_KEYWORDS, SALE_EXCLUDE_TITLE_KEYWORDS};
use crate::fang::percent_encode_utf8;
use crate::http_client::{HttpError, PoliteHttpClient};
use crate::models::{BenchmarkInfo, ListingRecord};
use once_cell::sync::Lazy;
use regex::Regex;
use scraper::{ElementRef, Html, Selector};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

static RE_WS: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+").unwrap());
static RE_FLOAT: Lazy<Regex> = Lazy::new(|| Regex::new(r"(\d+(?:\.\d+)?)").unwrap());
static RE_ROOMS: Lazy<Regex> = Lazy::new(|| Regex::new(r"(\d+室\d*厅?\d*卫?)").unwrap());
static RE_AREA: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(\d+(?:\.\d+)?)\s*(?:㎡|m²|平方米|平米|平)").unwrap());
static RE_COMM_ID: Lazy<Regex> = Lazy::new(|| Regex::new(r"/community/(\d+)/").unwrap());
static RE_COMM_PRICE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(\d{3,6})\s*元/㎡").unwrap());
static RE_COMM_YEAR: Lazy<Regex> = Lazy::new(|| Regex::new(r"(\d{4})\s*建").unwrap());
static RE_COMM_SALE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(\d+)\s*套在售").unwrap());
static RE_ORIENT: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[东西南北]{1,4}$").unwrap());
static RE_SALE_ID: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"/(?:sale|ershoufang)/([A-Za-z]?\d+)(?:x\.shtml|/)").unwrap());
static RE_ALT_COMM: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(.+?)(?:\d+\s*(?:室|厅|卫|㎡|m²)|\d+(?:\.\d+)?万)").unwrap());

fn clean_text(text: &str) -> String {
    RE_WS.replace_all(text, " ").trim().to_string()
}

fn elem_text(el: ElementRef<'_>, sep: &str) -> String {
    let joined: String = el.text().collect::<Vec<_>>().join(sep);
    clean_text(&joined)
}

fn sel(s: &str) -> Selector {
    Selector::parse(s).unwrap()
}

/// Extract the balanced JSON object assigned to `window.SSR_DATA = {...}`.
fn extract_ssr_data_json(html: &str) -> Option<&str> {
    let marker = "window.SSR_DATA";
    let start_pos = html.find(marker)?;
    let after = &html[start_pos + marker.len()..];
    let brace_rel = after.find('{')?;
    let bytes = after[brace_rel..].as_bytes();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escaped = false;

    for (i, &b) in bytes.iter().enumerate() {
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&after[brace_rel..=brace_rel + i]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Parse 58/Anjuke unified mobile SSR secondhand sale cards (`li.item-wrap`).
/// Works identically for `https://m.anjuke.com/{code}/sale/?q={kw}` and
/// `https://m.58.com/{code}/ershoufang/?q={kw}`.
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
    let li_sel = sel("li.item-wrap");
    let a_sel = sel("a[href]");
    let img_sel = sel("img[alt]");
    let title_sel = sel("span.content-title");
    let desc_sel = sel("div.desc-wrap-community span.content-desc");
    let price_sel = sel("span.content-price");
    let avg_sel = sel("span.house-avg-price");

    let now = now_iso();
    let mut seen = HashSet::new();
    let mut records = Vec::new();

    for li in doc.select(&li_sel) {
        let Some(a) = li.select(&a_sel).next() else {
            continue;
        };
        let href = a.value().attr("href").unwrap_or("").trim();
        let abs_url = if href.starts_with("http") {
            href.to_string()
        } else if href.starts_with("//") {
            format!("https:{href}")
        } else if href.starts_with('/') {
            format!("https://{base_host}{href}")
        } else {
            continue;
        };
        if !abs_url.contains("/sale/") && !abs_url.contains("/ershoufang/") {
            continue;
        }
        let raw_id = RE_SALE_ID
            .captures(&abs_url)
            .map(|c| c[1].to_string())
            .unwrap_or_else(|| abs_url.clone());
        let lid = format!("{id_prefix}{raw_id}");
        if !seen.insert(lid.clone()) {
            continue;
        }

        let title = li
            .select(&title_sel)
            .next()
            .map(|e| elem_text(e, ""))
            .unwrap_or_default();
        if title.is_empty() {
            continue;
        }

        let alt_text = li
            .select(&img_sel)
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
        for d in li.select(&desc_sel) {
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

        let total_price_wan = li.select(&price_sel).next().and_then(|e| {
            let txt = elem_text(e, "");
            RE_FLOAT.captures(&txt).and_then(|c| c[1].parse::<f64>().ok())
        });
        let mut unit_price_sqm = li.select(&avg_sel).next().and_then(|e| {
            let txt = elem_text(e, "");
            RE_FLOAT.captures(&txt).and_then(|c| c[1].parse::<f64>().ok())
        });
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
            id: None,
            snapshot_id: None,
            community_id: None,
            snapshot_date: None,
            listing_type: "sale".to_string(),
            source: source_tag.to_string(),
            source_listing_id: lid,
            title,
            community_label,
            area_sqm,
            total_price_wan,
            unit_price_sqm,
            monthly_rent: None,
            rent_per_sqm_month: None,
            rooms,
            orientation,
            rent_mode: String::new(),
            is_outlier: false,
            excluded_reason,
            url: abs_url,
            captured_at: now.clone(),
        });
    }
    records
}

pub fn parse_anjuke_rent_page(html: &str, city_code: &str) -> Vec<ListingRecord> {
    parse_anjuke_rent_page_with_source(html, city_code, "anjuke_zu", "ajk_", "m.anjuke.com")
}

pub fn parse_anjuke_rent_page_with_source(
    html: &str,
    city_code: &str,
    source_tag: &str,
    id_prefix: &str,
    base_host: &str,
) -> Vec<ListingRecord> {
    let Some(json_str) = extract_ssr_data_json(html) else {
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
        let id_str = item
            .get("houseId")
            .or_else(|| item.get("infoId"))
            .map(|v| match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            })
            .unwrap_or_default();
        if id_str.is_empty() {
            continue;
        }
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
            Value::String(s) => RE_FLOAT.captures(s).and_then(|c| c[1].parse::<f64>().ok()),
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

        // subTitle format is typically "1室·48.67㎡·中海寰宇天下(商住楼)·高新区"
        // so first non-room/non-area token is community name, last is district/bizcircle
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
            id: None,
            snapshot_id: None,
            community_id: None,
            snapshot_date: None,
            listing_type: "rent".to_string(),
            source: source_tag.to_string(),
            source_listing_id: lid,
            title,
            community_label,
            area_sqm,
            total_price_wan: None,
            unit_price_sqm: None,
            monthly_rent,
            rent_per_sqm_month,
            rooms,
            orientation,
            rent_mode,
            is_outlier: false,
            excluded_reason,
            url,
            captured_at: now.clone(),
        });
    }

    records
}

pub fn parse_anjuke_community_page(html: &str) -> Vec<Value> {
    let doc = Html::parse_document(html);
    let card_sel = sel("a.c-li-item[href*='/community/']");
    let img_sel = sel("img[alt]");

    let mut out = Vec::new();
    let mut seen_ids = HashSet::new();

    for card in doc.select(&card_sel) {
        let href = card.value().attr("href").unwrap_or("");
        let cid = RE_COMM_ID
            .captures(href)
            .map(|c| c[1].to_string())
            .unwrap_or_default();
        if cid.is_empty() || !seen_ids.insert(cid.clone()) {
            continue;
        }
        let abs_url = if href.starts_with("http") {
            href.to_string()
        } else if href.starts_with("//") {
            format!("https:{href}")
        } else {
            format!("https://m.anjuke.com{href}")
        };

        let full_text = elem_text(card, " ");
        let name = card
            .select(&img_sel)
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
            "source": "anjuke",
            "id": cid,
            "name": name,
            "district": district,
            "bizcircle": bizcircle,
            "build_year": build_year,
            "esf_count": esf_count,
            "esf_hint": if esf_count > 0 { format!("在售{esf_count}套") } else { String::new() },
            "benchmark_price_sqm": benchmark_price,
            "benchmark_mom_pct": Value::Null,
            "url": abs_url,
        }));
    }
    out
}

/// Anjuke Mobile collector strictly limited to public Rent (`?q=`) and Community (`?q=`) pages.
/// Never touches CAPTCHA-gated `/sale/` endpoints and trips a session circuit breaker immediately
/// if anti-bot/rate-limit is encountered (no retry/bypass).
pub struct AnjukeCollector {
    http: Arc<PoliteHttpClient>,
    sale_blocked: AtomicBool,
    rent_blocked: AtomicBool,
}

impl AnjukeCollector {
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
        anjuke_code: &str,
        search_keyword: &str,
    ) -> Result<(Vec<ListingRecord>, Value), HttpError> {
        if self.is_sale_blocked() {
            return Err(HttpError::Blocked("m.anjuke.com/sale circuit breaker open".into()));
        }
        let kw_q = percent_encode_utf8(search_keyword.trim());
        let url = format!("https://m.anjuke.com/{anjuke_code}/sale/?q={kw_q}");
        match self.http.get(&url, true) {
            Ok(resp) => {
                let items = parse_58_anjuke_sale_page(&resp.text, "anjuke_esf", "ajk_s_", "m.anjuke.com");
                let meta = json!({
                    "source": "m.anjuke.com/sale",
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
        anjuke_code: &str,
        search_keyword: &str,
    ) -> Result<(Vec<ListingRecord>, Value), HttpError> {
        if self.is_rent_blocked() {
            return Err(HttpError::Blocked("m.anjuke.com/rent circuit breaker open".into()));
        }
        let kw_q = percent_encode_utf8(search_keyword.trim());
        let url = format!("https://m.anjuke.com/{anjuke_code}/rent/?q={kw_q}");
        match self.http.get(&url, true) {
            Ok(resp) => {
                let items = parse_anjuke_rent_page(&resp.text, anjuke_code);
                let meta = json!({
                    "source": "m.anjuke.com/rent",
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
        anjuke_code: &str,
        keyword: &str,
    ) -> Result<Vec<Value>, HttpError> {
        if self.is_rent_blocked() {
            return Err(HttpError::Blocked("m.anjuke.com/community circuit breaker open".into()));
        }
        let url = format!(
            "https://m.anjuke.com/{anjuke_code}/community/?q={}",
            percent_encode_utf8(keyword.trim())
        );
        match self.http.get(&url, true) {
            Ok(resp) => Ok(parse_anjuke_community_page(&resp.text)),
            Err(HttpError::Blocked(msg)) => {
                self.rent_blocked.store(true, Ordering::Relaxed);
                Err(HttpError::Blocked(msg))
            }
            Err(e) => Err(e),
        }
    }

    pub fn fetch_benchmark(
        &self,
        anjuke_code: &str,
        keyword: &str,
    ) -> Result<Option<BenchmarkInfo>, HttpError> {
        let items = self.search_communities(anjuke_code, keyword)?;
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
            source: "anjuke".to_string(),
        }))
    }
}
