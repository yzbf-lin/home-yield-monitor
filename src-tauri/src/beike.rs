use crate::analytics::round_digits;
use crate::cities::CityInfo;
use crate::config::{now_iso, RENT_SHARED_KEYWORDS, SALE_EXCLUDE_TITLE_KEYWORDS};
use crate::fang::percent_encode_utf8;
use crate::http_client::{HttpError, HttpResponse, PoliteHttpClient};
use crate::models::{BenchmarkInfo, ListingRecord};
use once_cell::sync::Lazy;
use regex::Regex;
use scraper::{ElementRef, Html, Selector};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU8, Ordering};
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
static EMPTY_LISTINGS: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"没有找到(?:相关|符合条件的)房源|暂无(?:相关|符合条件的)房源|(?:共找到|为您找到)\s*0\s*套").unwrap()
});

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

#[derive(Clone, Copy)]
enum ListingChannel {
    Sale,
    Rent,
}

fn listing_page(html: &str, city_code: &str, channel: ListingChannel) -> Result<Vec<ListingRecord>, HttpError> {
    let doc = Html::parse_document(html);
    let (label, card_selector) = match channel {
        ListingChannel::Sale => ("二手房", sel("ul.sellListContent > li")),
        ListingChannel::Rent => ("租房", sel("div.content__list--item")),
    };
    let mut cards = Vec::new();
    let mut visible_text = String::new();
    let mut first_card_at = None;
    for node in doc.root_element().descendants() {
        let card = ElementRef::wrap(node).filter(|el| card_selector.matches(el));
        let text = node.value().as_text();
        if card.is_none() && text.is_none() {
            continue;
        }
        if node.ancestors().filter_map(ElementRef::wrap).any(|el| {
            matches!(el.value().name(), "head" | "script" | "style" | "template" | "noscript")
                || el.attr("hidden").is_some()
        }) {
            continue;
        }
        if let Some(el) = card {
            if el.attr("hidden").is_none() {
                first_card_at.get_or_insert(visible_text.len());
                cards.push(el);
            }
        } else if let Some(text) = text {
            if let Some((prefix, _)) = text.split_once("为您推荐").or_else(|| text.split_once("为你推荐")) {
                visible_text.push_str(prefix);
                break;
            }
            visible_text.push_str(text);
        }
    }
    let header_end = first_card_at.unwrap_or(visible_text.len());
    if EMPTY_LISTINGS.is_match(&visible_text[..header_end]) {
        return Ok(Vec::new());
    }
    let records = match channel {
        ListingChannel::Sale => sale_cards(cards, city_code),
        ListingChannel::Rent => rent_cards(cards, city_code),
    };
    if records.is_empty() && !EMPTY_LISTINGS.is_match(&visible_text) {
        return Err(HttpError::Other(format!("贝壳{label}页面未找到可解析的挂牌信息或零房源提示")));
    }
    Ok(records)
}

/// Parse Beike (`{code}.ke.com/ershoufang/...`) secondhand listing HTML.
pub fn parse_beike_esf_page(html: &str, city_code: &str) -> Vec<ListingRecord> {
    listing_page(html, city_code, ListingChannel::Sale).unwrap_or_default()
}

fn sale_cards(cards: Vec<ElementRef<'_>>, city_code: &str) -> Vec<ListingRecord> {
    let title_a_sel = sel("div.title a[href]");
    let pos_a_sel = sel("div.positionInfo a");
    let house_info_sel = sel("div.houseInfo");
    let total_sel = sel("div.totalPrice, div.totalPrice2");
    let unit_sel = sel("div.unitPrice");

    let now = now_iso();
    let mut seen = HashSet::new();
    let mut records = Vec::new();

    for li in cards {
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
    listing_page(html, city_code, ListingChannel::Rent).unwrap_or_default()
}

fn rent_cards(cards: Vec<ElementRef<'_>>, city_code: &str) -> Vec<ListingRecord> {
    let title_a_sel = sel("p.content__list--item--title a[href]");
    let des_sel = sel("p.content__list--item--des");
    let price_sel = sel("span.content__list--item-price em, span.content__list--item-price");

    let now = now_iso();
    let mut seen = HashSet::new();
    let mut records = Vec::new();

    for card in cards {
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

const ACCESS_READY: u8 = 0;
const ACCESS_LOGIN_REQUIRED: u8 = 1;
const ACCESS_BLOCKED: u8 = 2;

fn sale_page_urls(code: &str, keyword: &str, community_id: Option<&str>) -> Vec<String> {
    let base = format!("https://{code}.ke.com/ershoufang/");
    let keyword = keyword.trim();
    if keyword.is_empty() {
        return vec![base];
    }
    let filter = match community_id {
        Some(id) => format!("c{id}"),
        None => format!("rs{}", percent_encode_utf8(keyword)),
    };
    vec![format!("{base}{filter}/"), format!("{base}pg2{filter}/")]
}

/// Collect public listings or use a configured session when present.
pub struct BeikeCollector {
    http: Arc<PoliteHttpClient>,
    access_state: AtomicU8,
}

impl BeikeCollector {
    pub fn new(http: Arc<PoliteHttpClient>) -> Self {
        Self {
            http,
            access_state: AtomicU8::new(ACCESS_READY),
        }
    }

    pub fn is_blocked(&self) -> bool {
        self.access_state.load(Ordering::Relaxed) == ACCESS_BLOCKED
    }

    pub fn needs_login(&self) -> bool {
        self.access_state.load(Ordering::Relaxed) == ACCESS_LOGIN_REQUIRED
    }

    pub fn has_cookie(&self) -> bool {
        self.http.has_platform_cookie("beike")
    }

    pub fn reset_breakers(&self) {
        self.access_state.store(ACCESS_READY, Ordering::Relaxed);
    }

    fn check_access(&self) -> Result<(), HttpError> {
        match self.access_state.load(Ordering::Relaxed) {
            ACCESS_BLOCKED => Err(HttpError::Blocked("贝壳已要求安全验证，采集已停止".into())),
            ACCESS_LOGIN_REQUIRED => Err(HttpError::AuthRequired("贝壳已要求登录，请更新登录会话".into())),
            _ => Ok(()),
        }
    }

    fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
        self.check_access()?;
        self.http.get(url, false).inspect_err(|err| self.record_access_error(err))
    }

    fn record_access_error(&self, err: &HttpError) {
        let state = match err {
            HttpError::Blocked(_) => ACCESS_BLOCKED,
            HttpError::AuthRequired(_) => ACCESS_LOGIN_REQUIRED,
            HttpError::Other(_) => return,
        };
        self.access_state.fetch_max(state, Ordering::Relaxed);
    }

    /// Resolve a Beike `communityId` using the site's community search.
    pub fn resolve_community_id(&self, city: &CityInfo, keyword: &str) -> Option<String> {
        self.lookup_community_id(city, keyword).ok().flatten()
    }

    fn lookup_community_id(&self, city: &CityInfo, keyword: &str) -> Result<Option<String>, HttpError> {
        let (Some(code), Some(cid)) = (city.lianjia_code.as_deref(), city.lianjia_city_id) else {
            return Ok(None);
        };
        let kw_q = percent_encode_utf8(keyword.trim());
        let url = format!(
            "https://{code}.ke.com/api/headerSearch?channel=ershoufang&cityId={cid}&keyword={kw_q}"
        );
        let resp = match self.get(&url) {
            Ok(resp) => resp,
            Err(HttpError::Other(_)) => return Ok(None),
            Err(e) => return Err(e),
        };
        let Ok(payload) = serde_json::from_str::<Value>(&resp.text) else {
            return Ok(None);
        };
        let id = payload
            .get("data")
            .and_then(|d| d.get("result").or_else(|| d.get("data").and_then(|dd| dd.get("result"))))
            .and_then(|r| r.as_array())
            .and_then(|a| a.first())
            .and_then(|top| top.get("communityId"))
            .and_then(|v| match v {
                Value::String(s) if !s.is_empty() => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            });
        Ok(id)
    }

    pub fn fetch_sale_listings(
        &self,
        city: &CityInfo,
        search_keyword: &str,
    ) -> Result<(Vec<ListingRecord>, Value), HttpError> {
        self.check_access()?;
        let Some(code) = city.lianjia_code.as_deref() else {
            return Ok((Vec::new(), json!({"skipped": "unsupported_city"})));
        };
        let keyword = search_keyword.trim();
        let comm_id = if !keyword.is_empty() && self.has_cookie() {
            self.lookup_community_id(city, keyword)?
        } else {
            None
        };
        let mut seen = HashSet::new();
        let mut dedup = Vec::new();
        let mut pages_fetched = 0usize;

        for url in sale_page_urls(code, keyword, comm_id.as_deref()) {
            match self.get(&url) {
                Ok(resp) => {
                    pages_fetched += 1;
                    let items = listing_page(&resp.text, code, ListingChannel::Sale)?;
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
                Err(e @ (HttpError::Blocked(_) | HttpError::AuthRequired(_))) => return Err(e),
                Err(e) => {
                    if pages_fetched == 0 {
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
        self.check_access()?;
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
            match self.get(&url) {
                Ok(resp) => {
                    pages_fetched += 1;
                    let items = listing_page(&resp.text, code, ListingChannel::Rent)?;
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
                Err(e @ (HttpError::Blocked(_) | HttpError::AuthRequired(_))) => return Err(e),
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
        if self.has_cookie() {
            let kw_q = percent_encode_utf8(keyword.trim());
            let url = format!("https://{code}.ke.com/xiaoqu/rs{kw_q}/");
            match self.get(&url) {
                Ok(resp) => {
                    let items = parse_beike_xiaoqu_page(&resp.text, code);
                    if !items.is_empty() {
                        return Ok(items);
                    }
                }
                Err(HttpError::Other(_)) => (),
                Err(e) => return Err(e),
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
        let resp = self.get(&url)?;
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
        self.check_access()?;
        let Some(code) = city.lianjia_code.as_deref() else {
            return Ok(None);
        };
        let kw_q = percent_encode_utf8(keyword.trim());
        let url = format!("https://{code}.ke.com/xiaoqu/rs{kw_q}/");
        match self.get(&url) {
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
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sale_page_urls_keep_city_and_keyword_requests_separate() {
        let base = "https://fz.ke.com/ershoufang/";
        for keyword in ["", "  \t "] {
            assert_eq!(sale_page_urls("fz", keyword, None), [base]);
            assert_eq!(sale_page_urls("fz", keyword, Some("123")), [base]);
        }
        assert_eq!(
            sale_page_urls("fz", " 东 ", None),
            [format!("{base}rs%E4%B8%9C/"), format!("{base}pg2rs%E4%B8%9C/")]
        );
        assert_eq!(
            sale_page_urls("fz", "东", Some("123")),
            [format!("{base}c123/"), format!("{base}pg2c123/")]
        );
    }

    #[test]
    fn listing_pages_require_records_or_an_explicit_empty_result() {
        for channel in [ListingChannel::Sale, ListingChannel::Rent] {
            for html in [
                "<h2>共找到 <span>0</span> 套房源</h2>",
                "<p>没有找到符合条件的房源</p><h2>为您推荐</h2>",
                "<p>没有找到相关房源</p>",
            ] {
                assert!(listing_page(html, "fz", channel).unwrap().is_empty());
            }
            for html in [
                "<div id='app'></div>",
                "<script>const fallback = '没有找到相关房源';</script>",
                "<aside hidden>没有找到相关房源</aside>",
                "<ul class='sellListContent'><li>价格待加载</li></ul>",
                "<div class='content__list--item'>价格待加载</div>",
            ] {
                assert!(matches!(listing_page(html, "fz", channel), Err(HttpError::Other(_))));
            }
        }
    }

    #[test]
    fn recommendation_templates_do_not_hide_real_listings() {
        let card = "<ul class='sellListContent'><li><div class='title'><a href='/ershoufang/123.html'>两居</a></div><div class='totalPrice'>98万</div></li></ul>";
        let html = format!("<script>let header = '为您推荐';</script>{card}<h2>为您推荐</h2>{}", card.replace("123", "456"));
        let records = listing_page(&html, "fz", ListingChannel::Sale).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].source_listing_id, "bk_s_123");
        let empty = format!("<h2>共找到<span>0</span>套</h2>{card}");
        assert!(listing_page(&empty, "fz", ListingChannel::Sale).unwrap().is_empty());
    }

    #[test]
    fn access_errors_stop_further_requests_until_reset() {
        let collector = BeikeCollector::new(Arc::new(PoliteHttpClient::new()));
        assert!(collector.check_access().is_ok());
        collector.record_access_error(&HttpError::Other("unknown page".into()));
        assert!(collector.check_access().is_ok());

        collector.record_access_error(&HttpError::AuthRequired("login".into()));
        assert!(collector.needs_login());
        assert!(matches!(collector.get("http://127.0.0.1:0/"), Err(HttpError::AuthRequired(_))));
        collector.reset_breakers();
        assert!(collector.check_access().is_ok());

        collector.record_access_error(&HttpError::Blocked("verify".into()));
        assert!(collector.is_blocked());
        assert!(matches!(collector.get("http://127.0.0.1:0/"), Err(HttpError::Blocked(_))));
        collector.reset_breakers();
        assert!(collector.check_access().is_ok());
    }
}
