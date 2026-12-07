use crate::analytics::round_digits;
use crate::cities::CityInfo;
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
    Lazy::new(|| Regex::new(r"(\d+(?:\.\d+)?)\s*(?:㎡|m²|平米|平方米|平)").unwrap());
static RE_ESF_ID: Lazy<Regex> = Lazy::new(|| Regex::new(r"/ershoufang/(\d+)\.html").unwrap());
static RE_ZU_ID: Lazy<Regex> = Lazy::new(|| Regex::new(r"/zufang/([A-Za-z0-9]+)\.html").unwrap());
static RE_XQ_ID: Lazy<Regex> = Lazy::new(|| Regex::new(r"/xiaoqu/(\d+)/?").unwrap());
static RE_ORIENT: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[东西南北\s/]{1,8}$").unwrap());
static RE_YEAR: Lazy<Regex> = Lazy::new(|| Regex::new(r"(\d{4})年").unwrap());

fn clean_text(text: &str) -> String {
    RE_WS.replace_all(text, " ").trim().to_string()
}

fn elem_text(el: ElementRef<'_>, sep: &str) -> String {
    let joined: String = el.text().collect::<Vec<_>>().join(sep);
    clean_text(&joined)
}

fn parse_comma_float(text: &str) -> Option<f64> {
    let cleaned = text.replace(',', "");
    RE_FLOAT
        .captures(&cleaned)
        .and_then(|c| c[1].parse::<f64>().ok())
}

fn sel(s: &str) -> Selector {
    Selector::parse(s).unwrap()
}

/// Parse Beike (`{code}.ke.com/ershoufang/...`) secondhand listing HTML.
/// Handles both classic `ul.sellListContent li.clear` and `li.content__list--item`.
pub fn parse_beike_esf_page(html: &str, city_code: &str) -> Vec<ListingRecord> {
    if html.contains("没有找到相关房源") || html.contains("共找到<span> 0 </span>套") {
        return Vec::new();
    }
    let main_html = match html.find("为您推荐") {
        Some(pos) => &html[..pos],
        None => html,
    };

    let doc = Html::parse_document(main_html);
    let card_sel = sel("ul.sellListContent > li");
    let title_a_sel = sel("div.title a[href]");
    let pos_a_sel = sel("div.positionInfo a");
    let house_info_sel = sel("div.houseInfo");
    let total_sel = sel("div.totalPrice, div.totalPrice2");
    let unit_sel = sel("div.unitPrice");

    let now = now_iso();
    let mut seen = HashSet::new();
    let mut records = Vec::new();

    for li in doc.select(&card_sel) {
        let Some(a) = li.select(&title_a_sel).next() else {
            continue;
        };
        let href = a.value().attr("href").unwrap_or("").trim();
        let abs_url = if href.starts_with("http") {
            href.to_string()
        } else if href.starts_with('/') {
            format!("https://{city_code}.ke.com{href}")
        } else {
            continue;
        };
        if !abs_url.contains("/ershoufang/") {
            continue;
        }
        let raw_id = RE_ESF_ID
            .captures(&abs_url)
            .map(|c| c[1].to_string())
            .unwrap_or_else(|| abs_url.clone());
        let lid = format!("bk_s_{raw_id}");
        if !seen.insert(lid.clone()) {
            continue;
        }

        let title = elem_text(a, "");
        if title.is_empty() {
            continue;
        }
        let excluded_reason = if SALE_EXCLUDE_TITLE_KEYWORDS
            .iter()
            .any(|k| title.contains(k))
        {
            "foreclosure".to_string()
        } else {
            String::new()
        };

        let community_label = li
            .select(&pos_a_sel)
            .next()
            .map(|e| elem_text(e, ""))
            .unwrap_or_default();

        let hinfo = li
            .select(&house_info_sel)
            .next()
            .map(|e| elem_text(e, " "))
            .unwrap_or_default();

        let mut rooms = String::new();
        let mut area_sqm: Option<f64> = None;
        let mut orientation = String::new();
        for seg in hinfo.split('|') {
            let p = seg.trim();
            if area_sqm.is_none() && (p.contains("平米") || p.contains('㎡') || p.contains("m²")) {
                area_sqm = RE_AREA.captures(p).and_then(|c| c[1].parse::<f64>().ok());
            } else if rooms.is_empty() && RE_ROOMS.is_match(p) {
                rooms = RE_ROOMS
                    .captures(p)
                    .map(|c| c[1].to_string())
                    .unwrap_or_default();
            } else if orientation.is_empty() && RE_ORIENT.is_match(p) {
                orientation = p.replace(' ', "");
            }
        }
        if rooms.is_empty() {
            if let Some(c) = RE_ROOMS.captures(&title) {
                rooms = c[1].to_string();
            }
        }
        if area_sqm.is_none() {
            area_sqm = RE_AREA
                .captures(&hinfo)
                .or_else(|| RE_AREA.captures(&title))
                .and_then(|c| c[1].parse::<f64>().ok());
        }

        let total_price_wan = li
            .select(&total_sel)
            .next()
            .and_then(|e| parse_comma_float(&elem_text(e, "")));
        let mut unit_price_sqm = li
            .select(&unit_sel)
            .next()
            .and_then(|e| {
                e.value()
                    .attr("data-price")
                    .and_then(parse_comma_float)
                    .or_else(|| parse_comma_float(&elem_text(e, "")))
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
            source: "beike_esf".to_string(),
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

/// Parse Beike (`{code}.zu.ke.com/zufang/...`) rental listing HTML (`div.content__list--item`).
pub fn parse_beike_zu_page(html: &str, city_code: &str) -> Vec<ListingRecord> {
    if html.contains("没有找到符合条件的房源") || html.contains("共找到<span>0</span>套") {
        return Vec::new();
    }
    let main_html = match html.find("为您推荐") {
        Some(pos) => &html[..pos],
        None => html,
    };

    let doc = Html::parse_document(main_html);
    let card_sel = sel("div.content__list--item");
    let title_a_sel = sel("p.content__list--item--title a[href]");
    let des_sel = sel("p.content__list--item--des");
    let price_sel = sel("span.content__list--item-price em, span.content__list--item-price");

    let now = now_iso();
    let mut seen = HashSet::new();
    let mut records = Vec::new();

    for card in doc.select(&card_sel) {
        let Some(a) = card.select(&title_a_sel).next() else {
            continue;
        };
        let href = a.value().attr("href").unwrap_or("").trim();
        let abs_url = if href.starts_with("http") {
            href.to_string()
        } else if href.starts_with('/') {
            format!("https://{city_code}.zu.ke.com{href}")
        } else {
            continue;
        };
        let raw_id = RE_ZU_ID
            .captures(&abs_url)
            .map(|c| c[1].to_string())
            .unwrap_or_else(|| abs_url.clone());
        let lid = format!("bk_r_{raw_id}");
        if !seen.insert(lid.clone()) {
            continue;
        }

        let title = elem_text(a, "");
        if title.is_empty() {
            continue;
        }
        let is_shared = RENT_SHARED_KEYWORDS.iter().any(|k| title.contains(k));
        let excluded_reason = if is_shared {
            "shared_rent".to_string()
        } else {
            String::new()
        };
        let rent_mode = if is_shared { "合租" } else { "整租" };

        let des_text = card
            .select(&des_sel)
            .next()
            .map(|e| elem_text(e, " "))
            .unwrap_or_default();

        let area_sqm = RE_AREA
            .captures(&des_text)
            .or_else(|| RE_AREA.captures(&title))
            .and_then(|c| c[1].parse::<f64>().ok());
        let rooms = RE_ROOMS
            .captures(&des_text)
            .or_else(|| RE_ROOMS.captures(&title))
            .map(|c| c[1].to_string())
            .unwrap_or_default();

        // Title format: "整租·中海寰宇天下 2室1厅 南"
        let community_label = title
            .strip_prefix("整租·")
            .or_else(|| title.strip_prefix("合租·"))
            .or_else(|| title.strip_prefix("整租 "))
            .map(|s| s.split_whitespace().next().unwrap_or("").trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_default();

        let monthly_rent = card
            .select(&price_sel)
            .next()
            .and_then(|e| parse_comma_float(&elem_text(e, "")));
        let rent_per_sqm_month = match (monthly_rent, area_sqm) {
            (Some(mr), Some(ar)) if ar > 0.0 => Some(round_digits(mr / ar, 2)),
            _ => None,
        };
        if monthly_rent.is_none() {
            continue;
        }

        records.push(ListingRecord {
            id: None,
            snapshot_id: None,
            community_id: None,
            snapshot_date: None,
            listing_type: "rent".to_string(),
            source: "beike_zu".to_string(),
            source_listing_id: lid,
            title,
            community_label,
            area_sqm,
            total_price_wan: None,
            unit_price_sqm: None,
            monthly_rent,
            rent_per_sqm_month,
            rooms,
            orientation: String::new(),
            rent_mode: rent_mode.to_string(),
            is_outlier: false,
            excluded_reason,
            url: abs_url,
            captured_at: now.clone(),
        });
    }
    records
}

/// Parse Beike (`{code}.ke.com/xiaoqu/rs{kw}/`) community list HTML.
pub fn parse_beike_xiaoqu_page(html: &str, city_code: &str) -> Vec<Value> {
    let doc = Html::parse_document(html);
    let li_sel = sel("ul.listContent > li.xiaoquListItem");
    let title_a_sel = sel("div.title a[href]");
    let price_sel = sel("div.totalPrice span");
    let pos_sel = sel("div.positionInfo");

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for li in doc.select(&li_sel) {
        let Some(a) = li.select(&title_a_sel).next() else {
            continue;
        };
        let name = elem_text(a, "");
        if name.is_empty() || !seen.insert(name.clone()) {
            continue;
        }
        let href = a.value().attr("href").unwrap_or("").trim();
        let abs_url = if href.starts_with("http") {
            href.to_string()
        } else if href.starts_with('/') {
            format!("https://{city_code}.ke.com{href}")
        } else {
            String::new()
        };
        let xq_id = RE_XQ_ID
            .captures(&abs_url)
            .map(|c| c[1].to_string())
            .unwrap_or_default();
        let benchmark_price = li
            .select(&price_sel)
            .next()
            .and_then(|e| parse_comma_float(&elem_text(e, "")))
            .filter(|&p| p > 500.0);
        let pos_txt = li
            .select(&pos_sel)
            .next()
            .map(|e| elem_text(e, " "))
            .unwrap_or_default();
        let build_year = RE_YEAR
            .captures(&pos_txt)
            .map(|c| c[1].to_string())
            .unwrap_or_default();

        out.push(json!({
            "source": "beike",
            "source_label": "贝壳找房",
            "id": xq_id,
            "name": name,
            "district": pos_txt,
            "build_year": build_year,
            "benchmark_price_sqm": benchmark_price,
            "url": abs_url,
        }));
    }
    out
}

/// 贝壳找房 (`ke.com`) collector using user-provided logged-in Cookie (stored locally).
/// Never bypasses login walls or CAPTCHAs; cleanly reports `HttpError::AuthRequired`
/// when no Cookie is configured or when the user's session expires.
pub struct BeikeCollector {
    http: Arc<PoliteHttpClient>,
    blocked: AtomicBool,
}

impl BeikeCollector {
    pub fn new(http: Arc<PoliteHttpClient>) -> Self {
        Self {
            http,
            blocked: AtomicBool::new(false),
        }
    }

    pub fn is_blocked(&self) -> bool {
        self.blocked.load(Ordering::Relaxed)
    }

    pub fn has_cookie(&self) -> bool {
        self.http.has_platform_cookie("beike")
    }

    pub fn reset_breakers(&self) {
        self.blocked.store(false, Ordering::Relaxed);
    }

    fn require_cookie(&self) -> Result<(), HttpError> {
        if self.is_blocked() {
            return Err(HttpError::Blocked("beike circuit breaker open".into()));
        }
        if !self.has_cookie() {
            return Err(HttpError::AuthRequired(
                "未配置贝壳找房登录 Cookie（请在「数据源与 Cookie」中粘贴您本机登录 ke.com 后的 Cookie）".into(),
            ));
        }
        Ok(())
    }

    /// Resolve exact Beike `communityId` via public zero-auth `headerSearch` JSON API.
    pub fn resolve_community_id(&self, city: &CityInfo, keyword: &str) -> Option<String> {
        let code = city.lianjia_code.as_deref()?;
        let cid = city.lianjia_city_id?;
        let kw_q = percent_encode_utf8(keyword.trim());
        let url = format!(
            "https://{code}.ke.com/api/headerSearch?channel=ershoufang&cityId={cid}&keyword={kw_q}"
        );
        let resp = self.http.get(&url, false).ok()?;
        let payload: Value = serde_json::from_str(&resp.text).ok()?;
        let top = payload
            .get("data")
            .and_then(|d| d.get("result").or_else(|| d.get("data").and_then(|dd| dd.get("result"))))
            .and_then(|r| r.as_array())
            .and_then(|a| a.first())?;
        top.get("communityId").and_then(|v| match v {
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
    }

    pub fn fetch_sale_listings(
        &self,
        city: &CityInfo,
        search_keyword: &str,
    ) -> Result<(Vec<ListingRecord>, Value), HttpError> {
        self.require_cookie()?;
        let Some(code) = city.lianjia_code.as_deref() else {
            return Ok((Vec::new(), json!({"skipped": "unsupported_city"})));
        };
        let kw_q = percent_encode_utf8(search_keyword.trim());
        let comm_id = self.resolve_community_id(city, search_keyword);
        let mut seen = HashSet::new();
        let mut dedup = Vec::new();
        let mut pages_fetched = 0usize;

        for page in 1..=2 {
            let url = if let Some(ref cid) = comm_id {
                if page == 1 {
                    format!("https://{code}.ke.com/ershoufang/c{cid}/")
                } else {
                    format!("https://{code}.ke.com/ershoufang/pg{page}c{cid}/")
                }
            } else if page == 1 {
                format!("https://{code}.ke.com/ershoufang/rs{kw_q}/")
            } else {
                format!("https://{code}.ke.com/ershoufang/pg{page}rs{kw_q}/")
            };
            match self.http.get(&url, false) {
                Ok(resp) => {
                    pages_fetched += 1;
                    let items = parse_beike_esf_page(&resp.text, code);
                    let mut added = 0usize;
                    for rec in items {
                        if seen.insert(rec.source_listing_id.clone()) {
                            dedup.push(rec);
                            added += 1;
                        }
                    }
                    if added < 20 {
                        break;
                    }
                }
                Err(HttpError::Blocked(msg)) => {
                    self.blocked.store(true, Ordering::Relaxed);
                    return Err(HttpError::Blocked(msg));
                }
                Err(HttpError::AuthRequired(msg)) => {
                    return Err(HttpError::AuthRequired(msg));
                }
                Err(e) => {
                    if page == 1 {
                        return Err(e);
                    }
                    break;
                }
            }
        }

        let meta = json!({
            "source": "ke.com/ershoufang",
            "community_id": comm_id,
            "pages_fetched": pages_fetched,
            "unique_fetched": dedup.len(),
        });
        Ok((dedup, meta))
    }

    pub fn fetch_rent_listings(
        &self,
        city: &CityInfo,
        search_keyword: &str,
    ) -> Result<(Vec<ListingRecord>, Value), HttpError> {
        self.require_cookie()?;
        let Some(code) = city.lianjia_code.as_deref() else {
            return Ok((Vec::new(), json!({"skipped": "unsupported_city"})));
        };
        let kw_q = percent_encode_utf8(search_keyword.trim());
        let mut seen = HashSet::new();
        let mut dedup = Vec::new();
        let mut pages_fetched = 0usize;

        for page in 1..=2 {
            // rt200600000001 = whole-unit rental (整租)
            let url = if page == 1 {
                format!("https://{code}.zu.ke.com/zufang/rt200600000001rs{kw_q}/")
            } else {
                format!("https://{code}.zu.ke.com/zufang/pg{page}rt200600000001rs{kw_q}/")
            };
            match self.http.get(&url, false) {
                Ok(resp) => {
                    pages_fetched += 1;
                    let items = parse_beike_zu_page(&resp.text, code);
                    let mut added = 0usize;
                    for rec in items {
                        if seen.insert(rec.source_listing_id.clone()) {
                            dedup.push(rec);
                            added += 1;
                        }
                    }
                    if added < 20 {
                        break;
                    }
                }
                Err(HttpError::Blocked(msg)) => {
                    self.blocked.store(true, Ordering::Relaxed);
                    return Err(HttpError::Blocked(msg));
                }
                Err(HttpError::AuthRequired(msg)) => {
                    return Err(HttpError::AuthRequired(msg));
                }
                Err(e) => {
                    if page == 1 {
                        return Err(e);
                    }
                    break;
                }
            }
        }

        let meta = json!({
            "source": "zu.ke.com/zufang",
            "pages_fetched": pages_fetched,
            "unique_fetched": dedup.len(),
        });
        Ok((dedup, meta))
    }

    pub fn search_communities(
        &self,
        city: &CityInfo,
        keyword: &str,
    ) -> Result<Vec<Value>, HttpError> {
        let Some(code) = city.lianjia_code.as_deref() else {
            return Ok(Vec::new());
        };
        // If user has Cookie, fetch full xiaoqu page with benchmark price; otherwise use public headerSearch!
        if self.has_cookie() && !self.is_blocked() {
            let kw_q = percent_encode_utf8(keyword.trim());
            let url = format!("https://{code}.ke.com/xiaoqu/rs{kw_q}/");
            if let Ok(resp) = self.http.get(&url, false) {
                let items = parse_beike_xiaoqu_page(&resp.text, code);
                if !items.is_empty() {
                    return Ok(items);
                }
            }
        }

        // Public zero-auth fallback via headerSearch
        let Some(cid) = city.lianjia_city_id else {
            return Ok(Vec::new());
        };
        let kw_q = percent_encode_utf8(keyword.trim());
        let url = format!(
            "https://{code}.ke.com/api/headerSearch?channel=xiaoqu&cityId={cid}&keyword={kw_q}"
        );
        let resp = self.http.get(&url, false)?;
        let Ok(payload) = serde_json::from_str::<Value>(&resp.text) else {
            return Ok(Vec::new());
        };
        let Some(arr) = payload
            .get("data")
            .and_then(|d| d.get("result").or_else(|| d.get("data").and_then(|dd| dd.get("result"))))
            .and_then(|r| r.as_array())
        else {
            return Ok(Vec::new());
        };
        let out = arr
            .iter()
            .take(8)
            .filter_map(|it| {
                let title = it.get("title")?.as_str()?.split('(').next()?.trim().to_string();
                if title.is_empty() {
                    return None;
                }
                let count = it.get("count").and_then(|v| v.as_i64()).unwrap_or(0);
                Some(json!({
                    "source": "beike",
                    "source_label": "贝壳找房",
                    "name": title,
                    "district": it.get("region").and_then(|v| v.as_str()).unwrap_or(""),
                    "esf_hint": if count > 0 { format!("在售{count}套") } else { String::new() },
                    "benchmark_price_sqm": Value::Null,
                    "matched_query": keyword,
                }))
            })
            .collect();
        Ok(out)
    }

    pub fn fetch_benchmark(
        &self,
        city: &CityInfo,
        keyword: &str,
    ) -> Result<Option<BenchmarkInfo>, HttpError> {
        self.require_cookie()?;
        let Some(code) = city.lianjia_code.as_deref() else {
            return Ok(None);
        };
        let kw_q = percent_encode_utf8(keyword.trim());
        let url = format!("https://{code}.ke.com/xiaoqu/rs{kw_q}/");
        match self.http.get(&url, false) {
            Ok(resp) => {
                let items = parse_beike_xiaoqu_page(&resp.text, code);
                let Some(top) = items.first() else {
                    return Ok(None);
                };
                Ok(Some(BenchmarkInfo {
                    fang_newcode: String::new(),
                    community_name: top.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    district: top.get("district").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    bizcircle: String::new(),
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
                    source: "beike".to_string(),
                }))
            }
            Err(HttpError::Blocked(msg)) => {
                self.blocked.store(true, Ordering::Relaxed);
                Err(HttpError::Blocked(msg))
            }
            Err(e) => Err(e),
        }
    }
}
