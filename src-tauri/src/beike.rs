pub(crate) mod session;

use crate::analytics::round_digits;
use crate::cities::CityInfo;
use crate::config::{now_iso, RENT_SHARED_KEYWORDS, SALE_EXCLUDE_TITLE_KEYWORDS};
use crate::http_client::{BlockedReason, HttpError, HttpResponse, PoliteHttpClient};
use crate::models::{BenchmarkInfo, ListingRecord};
use crate::parse_util::{
    abs_url, elem_text, json_id, parse_comma_float, percent_encode_utf8, sel, RE_AREA, RE_ROOMS,
    RE_YEAR,
};
use regex::Regex;
use scraper::{ElementRef, Html};
use serde_json::{json, Value};
use session::{safe_beike_listing_url, BeikeSessionManager};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, LazyLock};
use url::Url;

static RE_ESF_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/ershoufang/(\d+)\.html").unwrap());
static RE_ZU_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/zufang/([A-Za-z0-9]+)\.html").unwrap());
static RE_XQ_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/xiaoqu/(\d+)/?").unwrap());
static RE_ORIENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[东西南北\s/]{1,8}$").unwrap());
static EMPTY_LISTINGS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"没有找到(?:相关|符合条件的)房源|暂无(?:相关|符合条件的)房源|(?:共找到|为您找到)\s*0\s*套").unwrap()
});
static EMPTY_COMMUNITIES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"没有找到(?:相关|符合条件的)小区|暂无(?:相关|符合条件的)小区|(?:共找到|为您找到)\s*0\s*个小区").unwrap()
});

#[derive(Clone, Copy)]
enum ListingChannel {
    Sale,
    Rent,
}

fn visible_results<'a>(doc: &'a Html, card_selector: &scraper::Selector) -> (Vec<ElementRef<'a>>, String, usize) {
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
    (cards, visible_text, header_end)
}

fn listing_page(html: &str, city_code: &str, channel: ListingChannel) -> Result<Vec<ListingRecord>, HttpError> {
    let doc = Html::parse_document(html);
    listing_records(&doc, city_code, channel)
}

fn listing_records(doc: &Html, city_code: &str, channel: ListingChannel) -> Result<Vec<ListingRecord>, HttpError> {
    let (label, card_selector) = match channel {
        ListingChannel::Sale => ("二手房", sel!("ul.sellListContent > li")),
        ListingChannel::Rent => ("租房", sel!("div.content__list--item")),
    };
    let (cards, visible_text, header_end) = visible_results(doc, card_selector);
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

pub fn parse_beike_esf_page(html: &str, city_code: &str) -> Vec<ListingRecord> {
    listing_page(html, city_code, ListingChannel::Sale).unwrap_or_default()
}

fn sale_cards(cards: Vec<ElementRef<'_>>, city_code: &str) -> Vec<ListingRecord> {
    let origin = format!("https://{city_code}.ke.com");
    let now = now_iso();
    let mut seen = HashSet::new();
    let mut records = Vec::new();

    for li in cards {
        let Some(a) = li.select(sel!("div.title a[href]")).next() else {
            continue;
        };
        let href = a.value().attr("href").unwrap_or("").trim();
        if !(href.starts_with("http://") || href.starts_with("https://") || href.starts_with('/')) {
            continue;
        }
        let url = abs_url(href, &origin);
        if !url.contains("/ershoufang/") {
            continue;
        }
        let raw_id = RE_ESF_ID
            .captures(&url)
            .map(|c| c[1].to_string())
            .unwrap_or_else(|| url.clone());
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
            .select(sel!("div.positionInfo a"))
            .next()
            .map(|e| elem_text(e, ""))
            .unwrap_or_default();

        let hinfo = li
            .select(sel!("div.houseInfo"))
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
            .select(sel!("div.totalPrice, div.totalPrice2"))
            .next()
            .and_then(|e| parse_comma_float(&elem_text(e, "")));
        let mut unit_price_sqm = li
            .select(sel!("div.unitPrice"))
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
            listing_type: "sale".to_string(),
            source: "beike_esf".to_string(),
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

pub fn parse_beike_zu_page(html: &str, city_code: &str) -> Vec<ListingRecord> {
    listing_page(html, city_code, ListingChannel::Rent).unwrap_or_default()
}

fn rent_cards(cards: Vec<ElementRef<'_>>, city_code: &str) -> Vec<ListingRecord> {
    let origin = format!("https://{city_code}.zu.ke.com");
    let now = now_iso();
    let mut seen = HashSet::new();
    let mut records = Vec::new();

    for card in cards {
        let Some(a) = card.select(sel!("p.content__list--item--title a[href]")).next() else {
            continue;
        };
        let href = a.value().attr("href").unwrap_or("").trim();
        if !(href.starts_with("http://") || href.starts_with("https://") || href.starts_with('/')) {
            continue;
        }
        let url = abs_url(href, &origin);
        let raw_id = RE_ZU_ID
            .captures(&url)
            .map(|c| c[1].to_string())
            .unwrap_or_else(|| url.clone());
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
            .select(sel!("p.content__list--item--des"))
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

        let community_label = title
            .strip_prefix("整租·")
            .or_else(|| title.strip_prefix("合租·"))
            .or_else(|| title.strip_prefix("整租 "))
            .map(|s| s.split_whitespace().next().unwrap_or("").trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_default();

        let monthly_rent = card
            .select(sel!("span.content__list--item-price em, span.content__list--item-price"))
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
            listing_type: "rent".to_string(),
            source: "beike_zu".to_string(),
            source_listing_id: lid,
            title,
            community_label,
            area_sqm,
            monthly_rent,
            rent_per_sqm_month,
            rooms,
            rent_mode: rent_mode.to_string(),
            excluded_reason,
            url,
            captured_at: now.clone(),
            ..Default::default()
        });
    }
    records
}

pub fn parse_beike_xiaoqu_page(html: &str, city_code: &str) -> Vec<Value> {
    let doc = Html::parse_document(html);
    community_cards(doc.select(sel!("ul.listContent > li.xiaoquListItem")), city_code)
}

fn community_cards<'a>(cards: impl IntoIterator<Item = ElementRef<'a>>, city_code: &str) -> Vec<Value> {
    let origin = format!("https://{city_code}.ke.com");

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for li in cards {
        let Some(a) = li.select(sel!("div.title a[href]")).next() else {
            continue;
        };
        let name = elem_text(a, "");
        if name.is_empty() || !seen.insert(name.clone()) {
            continue;
        }
        let href = a.value().attr("href").unwrap_or("").trim();
        let url = if href.starts_with("http://") || href.starts_with("https://") || href.starts_with('/') {
            abs_url(href, &origin)
        } else {
            String::new()
        };
        let xq_id = RE_XQ_ID
            .captures(&url)
            .map(|c| c[1].to_string())
            .unwrap_or_default();
        let benchmark_price = li
            .select(sel!("div.totalPrice span"))
            .next()
            .and_then(|e| parse_comma_float(&elem_text(e, "")))
            .filter(|&p| p > 500.0);
        let pos_txt = li
            .select(sel!("div.positionInfo"))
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
            "url": url,
        }));
    }
    out
}

const ACCESS_READY: u8 = 0;
const ACCESS_LOGIN_REQUIRED: u8 = 1;
const ACCESS_BLOCKED: u8 = 2;
const BEIKE_CIRCUIT_OPEN: &str = "贝壳已要求安全验证，采集已停止";
const BEIKE_LOGIN_REQUIRED: &str = "贝壳已要求登录，请更新登录会话";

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

pub(crate) fn sale_search_url(code: &str, keyword: &str) -> Option<String> {
    let first_page = sale_page_urls(code, keyword, None).into_iter().next()?;
    safe_beike_listing_url(&first_page)
}

fn rent_page_url(code: &str, keyword: &str, page: usize) -> String {
    let keyword = keyword.trim();
    let search = if keyword.is_empty() {
        String::new()
    } else {
        format!("rs{}", percent_encode_utf8(keyword).replace('+', "%20"))
    };
    let prefix = if page == 1 {
        String::new()
    } else {
        format!("pg{page}")
    };
    format!("https://{code}.zu.ke.com/zufang/{prefix}rt200600000001{search}/")
}

pub(crate) fn rent_verification_url(code: &str, keyword: &str) -> Option<String> {
    if !crate::cities::is_beike_city_code(code) {
        return None;
    }
    safe_beike_listing_url(&rent_page_url(code, keyword, 1))
}

pub(crate) fn verification_list_url(page: &str) -> Option<Url> {
    let url = Url::parse(&safe_beike_listing_url(page)?).ok()?;
    let (path, _) = url::form_urlencoded::parse(url.path().as_bytes()).next()?;
    let mut segments = path.trim_matches('/').split('/');
    let section = segments.next()?;
    for (index, segment) in segments.enumerate() {
        if segment.ends_with(".html")
            || (section == "xiaoqu" && index == 0 && segment.bytes().all(|b| b.is_ascii_digit()))
        {
            return None;
        }
    }
    Some(url)
}

fn verification_count(url: &Url, response: HttpResponse) -> Result<usize, HttpError> {
    if response.status != 200 {
        return Err(HttpError::Other(format!(
            "贝壳列表复核收到 HTTP {}",
            response.status
        )));
    }
    let code = url
        .host_str()
        .and_then(|h| h.split('.').next())
        .unwrap_or("");
    let doc = Html::parse_document(&response.text);
    if let Some(el) = doc.select(sel!("head > title")).next() {
        let title = elem_text(el, "");
        if ["安全验证", "人机验证", "验证码"]
            .iter()
            .any(|term| title.contains(term))
        {
            return Err(HttpError::Blocked("贝壳返回了安全验证页面".into()));
        }
        if title.contains("登录") {
            return Err(HttpError::AuthRequired(
                "贝壳返回了登录页面，请更新登录会话".into(),
            ));
        }
        if ["房源详情", "小区详情"]
            .iter()
            .any(|term| title.contains(term))
        {
            return Err(HttpError::Other(
                "贝壳返回的页面不是可确认的公开列表".into(),
            ));
        }
    }
    match url.path_segments().and_then(|mut parts| parts.next()) {
        Some("ershoufang") => {
            listing_records(&doc, code, ListingChannel::Sale).map(|records| records.len())
        }
        Some("zufang") => {
            listing_records(&doc, code, ListingChannel::Rent).map(|records| records.len())
        }
        Some("xiaoqu") => {
            let (cards, text, header_end) =
                visible_results(&doc, sel!("ul.listContent > li.xiaoquListItem"));
            if EMPTY_COMMUNITIES.is_match(&text[..header_end]) {
                return Ok(0);
            }
            let count = community_cards(cards, code)
                .iter()
                .filter(|v| v["id"].as_str().is_some_and(|s| !s.is_empty()))
                .count();
            if count > 0 || EMPTY_COMMUNITIES.is_match(&text) {
                Ok(count)
            } else {
                Err(HttpError::Other(
                    "贝壳页面未找到可确认的小区列表或零结果提示".into(),
                ))
            }
        }
        _ => Err(HttpError::Other("贝壳暂不支持复核该页面".into())),
    }
}

pub(crate) struct BeikeCollector {
    session: BeikeSessionManager,
    access_state: AtomicU8,
}

impl BeikeCollector {
    pub(crate) fn new(http: Arc<PoliteHttpClient>) -> Self {
        Self {
            session: BeikeSessionManager::new(http),
            access_state: AtomicU8::new(ACCESS_READY),
        }
    }

    pub(crate) fn is_blocked(&self) -> bool {
        self.access_state.load(Ordering::Relaxed) == ACCESS_BLOCKED
    }

    pub(crate) fn needs_login(&self) -> bool {
        self.access_state.load(Ordering::Relaxed) == ACCESS_LOGIN_REQUIRED
    }

    pub(crate) fn set_cookie(&self, cookie: &str) {
        self.session.set_cookie(cookie);
    }

    pub(crate) fn has_cookie(&self) -> bool {
        self.session.has_cookie()
    }

    pub(crate) fn cookie_meta(&self) -> (bool, String, usize) {
        self.session.cookie_meta()
    }

    pub(crate) fn session_mode(&self) -> &'static str {
        self.session.session_mode()
    }

    pub(crate) fn reset_breakers(&self) {
        self.access_state.store(ACCESS_READY, Ordering::Relaxed);
    }

    pub(crate) fn clear_login_requirement(&self) {
        let _ = self.access_state.compare_exchange(
            ACCESS_LOGIN_REQUIRED, ACCESS_READY, Ordering::Relaxed, Ordering::Relaxed,
        );
    }

    fn check_access(&self) -> Result<(), HttpError> {
        match self.access_state.load(Ordering::Relaxed) {
            ACCESS_BLOCKED => Err(HttpError::Blocked(BlockedReason::local_gate(
                BEIKE_CIRCUIT_OPEN,
            ))),
            ACCESS_LOGIN_REQUIRED => Err(HttpError::AuthRequired(BlockedReason::local_gate(
                BEIKE_LOGIN_REQUIRED,
            ))),
            _ => Ok(()),
        }
    }

    fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
        self.check_access()?;
        self.session
            .get(url)
            .inspect_err(|err| self.record_access_error(err))
    }

    pub(crate) fn verify_public_page(&self, page: &str) -> Result<usize, HttpError> {
        let url = verification_list_url(page)
            .ok_or_else(|| HttpError::Other("贝壳复核需要受支持城市的公开列表页".into()))?;
        self.check_access()?;
        self.session
            .get_once(url.as_str())
            .and_then(|response| verification_count(&url, response))
            .inspect_err(|err| self.record_access_error(err))
    }

    fn record_access_error(&self, err: &HttpError) {
        let state = match err {
            HttpError::Blocked(_) => ACCESS_BLOCKED,
            HttpError::AuthRequired(_) => ACCESS_LOGIN_REQUIRED,
            HttpError::Other(_) => return,
        };
        self.access_state.fetch_max(state, Ordering::Relaxed);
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
            .and_then(|top| json_id(top, "communityId"));
        Ok(id)
    }

    fn fetch_paginated_channel(
        &self,
        code: &str,
        channel: ListingChannel,
        urls: impl IntoIterator<Item = String>,
    ) -> Result<(Vec<ListingRecord>, usize), HttpError> {
        let mut seen = HashSet::new();
        let mut dedup = Vec::new();
        let mut pages_fetched = 0usize;

        for url in urls {
            match self.get(&url) {
                Ok(resp) => {
                    pages_fetched += 1;
                    let items = listing_page(&resp.text, code, channel)?;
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
        Ok((dedup, pages_fetched))
    }

    pub(crate) fn fetch_sale_listings(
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
        let (dedup, pages_fetched) = self.fetch_paginated_channel(
            code,
            ListingChannel::Sale,
            sale_page_urls(code, keyword, comm_id.as_deref()),
        )?;

        let meta = json!({
            "source": "ke.com/ershoufang",
            "community_id": comm_id,
            "pages_fetched": pages_fetched,
            "unique_fetched": dedup.len(),
        });
        Ok((dedup, meta))
    }

    pub(crate) fn fetch_rent_listings(
        &self,
        city: &CityInfo,
        search_keyword: &str,
    ) -> Result<(Vec<ListingRecord>, Value), HttpError> {
        self.check_access()?;
        let Some(code) = city.lianjia_code.as_deref() else {
            return Ok((Vec::new(), json!({"skipped": "unsupported_city"})));
        };
        let (dedup, pages_fetched) = self.fetch_paginated_channel(
            code,
            ListingChannel::Rent,
            (1..=2).map(|page| rent_page_url(code, search_keyword, page)),
        )?;

        let meta = json!({
            "source": "zu.ke.com/zufang",
            "pages_fetched": pages_fetched,
            "unique_fetched": dedup.len(),
        });
        Ok((dedup, meta))
    }

    pub(crate) fn search_communities(
        &self,
        city: &CityInfo,
        keyword: &str,
    ) -> Result<Vec<Value>, HttpError> {
        let Some(code) = city.lianjia_code.as_deref() else {
            return Ok(Vec::new());
        };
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

    pub(crate) fn fetch_benchmark(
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
                    community_name: top.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    district: top.get("district").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    build_year: top.get("build_year").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    benchmark_price_sqm: top.get("benchmark_price_sqm").and_then(|v| v.as_f64()),
                    source_url: top.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    source: "beike".to_string(),
                    ..Default::default()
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
    fn verification_targets_are_list_views_and_whole_unit_rent_paths_are_shared() {
        let rent = "https://fz.zu.ke.com/zufang/";
        assert_eq!(
            rent_verification_url("fz", " ").unwrap(),
            format!("{rent}rt200600000001/")
        );
        let keyword = " 东 区 ";
        let expected = format!("{rent}rt200600000001rs%E4%B8%9C%20%E5%8C%BA/");
        assert_eq!(
            rent_verification_url("fz", keyword).as_deref(),
            Some(expected.as_str())
        );
        assert_eq!(rent_page_url("fz", keyword, 1), expected);
        assert!(verification_list_url(&expected).is_some());
        assert!(rent_verification_url("example.org", keyword).is_none());
        for page in [
            "https://fz.ke.com/ershoufang/123.html",
            "https://fz.zu.ke.com/zufang/FZ0123%2Ehtml",
            "https://fz.ke.com/xiaoqu/%31%32%33/",
            "https://other.test/ershoufang/",
            "https://fz.ke.com/api/headerSearch",
        ] {
            assert!(verification_list_url(page).is_none(), "{page}");
        }
    }

    #[test]
    fn verification_requires_a_result_or_explicit_zero_in_the_requested_channel() {
        let count = |path, html: &str| {
            verification_count(
                &verification_list_url(path).unwrap(),
                HttpResponse {
                    status: 200,
                    text: html.to_owned(),
                },
            )
        };
        let sale = "https://fz.ke.com/ershoufang/rsabc/";
        let rent = "https://fz.zu.ke.com/zufang/rt200600000001/";
        let community = "https://fz.ke.com/xiaoqu/rsabc/";
        let card = "<ul class='listContent'><li class='xiaoquListItem'><div class='title'><a href='/xiaoqu/321/'>ABC</a></div></li></ul>";
        assert_eq!(count(community, card).unwrap(), 1);
        assert!(count(sale, card).is_err());
        for page in [sale, rent] {
            assert_eq!(count(page, "<p>共找到<span>0</span>套房源</p>").unwrap(), 0);
            assert!(count(page, "<title>房源详情</title><p>共找到0套房源</p>").is_err());
            assert!(count(page, "<title>安全验证</title><p>共找到0套房源</p>").is_err());
        }
        assert_eq!(count(community, "共找到<span>0</span>个小区").unwrap(), 0);
        assert!(count(community, "共找到0套房源").is_err());
        assert!(count(community, "<aside hidden>没有找到相关小区</aside>").is_err());
        assert!(count(community, &format!("为您推荐{card}")).is_err());
        let collector = BeikeCollector::new(Arc::new(PoliteHttpClient::new()));
        collector.record_access_error(&HttpError::Blocked("test".into()));
        assert!(matches!(
            collector.verify_public_page(rent),
            Err(HttpError::Blocked(_))
        ));
    }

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
