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
static RE_SIGNED_FLOAT: Lazy<Regex> = Lazy::new(|| Regex::new(r"([+-]?\d+(?:\.\d+)?)").unwrap());
static RE_917_ID: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"/(?:sell|chuzu|xiaoqu)/([0-9a-zA-Z_-]+)\.html").unwrap());
static RE_ROOMS: Lazy<Regex> = Lazy::new(|| Regex::new(r"(\d+室\d*厅?\d*卫?)").unwrap());
static RE_AREA: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(\d+(?:\.\d+)?)\s*(?:m²|㎡|平方米|平米|平)").unwrap());
static RE_ORIENT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(南北|东西|[东西南北]{1,2})朝向").unwrap());
static RE_YEAR: Lazy<Regex> = Lazy::new(|| Regex::new(r"(\d{4})年").unwrap());

fn clean_text(text: &str) -> String {
    RE_WS.replace_all(text, " ").trim().to_string()
}

fn elem_text(el: ElementRef<'_>, sep: &str) -> String {
    let joined: String = el.text().collect::<Vec<_>>().join(sep);
    clean_text(&joined)
}

fn parse_float(text: &str) -> Option<f64> {
    RE_FLOAT
        .captures(text)
        .and_then(|c| c[1].parse::<f64>().ok())
}

fn sel(s: &str) -> Selector {
    Selector::parse(s).unwrap()
}

fn abs_917_url(href: &str, host: &str) -> String {
    if href.is_empty() {
        return String::new();
    }
    if href.starts_with("http://") || href.starts_with("https://") {
        return href.to_string();
    }
    if href.starts_with("//") {
        return format!("https:{href}");
    }
    if href.starts_with('/') {
        return format!("https://{host}{href}");
    }
    format!("https://{host}/{href}")
}

fn slice_before_recommendations(html: &str) -> Option<&str> {
    if html.contains("没有符合条件的结果") || html.contains("抱歉，没有找到") {
        return None;
    }
    if let Some(pos) = html.find("猜你喜欢") {
        return Some(&html[..pos]);
    }
    Some(html)
}

pub fn parse_917_sell_page(html: &str, host: &str) -> (Vec<ListingRecord>, bool) {
    let has_next = html.contains(">下一页<") || html.contains("pn2/");
    let Some(main_html) = slice_before_recommendations(html) else {
        return (Vec::new(), false);
    };

    let doc = Html::parse_document(main_html);
    let card_sel = sel("div.list.rel");
    let title_a_sel = sel("p.title a[href]");
    let p_sel = sel("p");
    let hlist_a_sel = sel("p.hlistP a");
    let price_sel = sel("div.moreInfo span.price");
    let danjia_sel = sel("div.moreInfo p.danjia");

    let now = now_iso();
    let mut records = Vec::new();
    for card in doc.select(&card_sel) {
        let Some(a) = card.select(&title_a_sel).next() else {
            continue;
        };
        let href = a.value().attr("href").unwrap_or("");
        if !href.contains("/sell/") {
            continue;
        }
        let abs_url = abs_917_url(href, host);
        let lid = RE_917_ID
            .captures(href)
            .map(|c| format!("917_{}", &c[1]))
            .unwrap_or_else(|| abs_url.clone());

        let title = a
            .value()
            .attr("title")
            .map(clean_text)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| elem_text(a, ""));

        let card_text = elem_text(card, " ");
        let prefix80: String = card_text.chars().take(80).collect();
        let excluded_reason = if SALE_EXCLUDE_TITLE_KEYWORDS
            .iter()
            .any(|k| title.contains(k) || prefix80.contains(k))
        {
            "foreclosure".to_string()
        } else {
            String::new()
        };

        let mut rooms = String::new();
        let mut area_sqm: Option<f64> = None;
        let mut orientation = String::new();

        for p in card.select(&p_sel) {
            let pt = elem_text(p, " ");
            if rooms.is_empty() {
                if let Some(c) = RE_ROOMS.captures(&pt) {
                    rooms = c[1].to_string();
                }
            }
            if area_sqm.is_none() && (pt.contains("m²") || pt.contains('㎡') || pt.contains('平')) {
                if let Some(c) = RE_AREA.captures(&pt) {
                    area_sqm = c[1].parse::<f64>().ok();
                }
            }
            if orientation.is_empty() {
                if let Some(c) = RE_ORIENT.captures(&pt) {
                    orientation = c[1].to_string();
                }
            }
        }
        if area_sqm.is_none() {
            if let Some(c) = RE_AREA.captures(&title) {
                area_sqm = c[1].parse::<f64>().ok();
            }
        }

        let mut community_label = String::new();
        for ha in card.select(&hlist_a_sel) {
            let h = ha.value().attr("href").unwrap_or("");
            if h.contains("/sell/x") || h.contains("/xiaoqu/") {
                community_label = ha
                    .value()
                    .attr("title")
                    .map(clean_text)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| elem_text(ha, ""));
                if !community_label.is_empty() {
                    break;
                }
            }
        }
        if community_label.is_empty() {
            if let Some(first_a) = card.select(&hlist_a_sel).next() {
                community_label = elem_text(first_a, "");
            }
        }

        let mut total_price_wan = card
            .select(&price_sel)
            .next()
            .and_then(|el| parse_float(&elem_text(el, "")));
        let mut unit_price_sqm = card
            .select(&danjia_sel)
            .next()
            .and_then(|el| parse_float(&elem_text(el, "")));

        if unit_price_sqm.is_none() {
            if let (Some(tp), Some(ar)) = (total_price_wan, area_sqm) {
                if ar > 0.0 {
                    unit_price_sqm = Some(round_digits(tp * 10000.0 / ar, 1));
                }
            }
        } else if total_price_wan.is_none() {
            if let (Some(up), Some(ar)) = (unit_price_sqm, area_sqm) {
                if ar > 0.0 {
                    total_price_wan = Some(round_digits(up * ar / 10000.0, 2));
                }
            }
        }

        records.push(ListingRecord {
            id: None,
            snapshot_id: None,
            community_id: None,
            snapshot_date: None,
            listing_type: "sale".to_string(),
            source: "917fc_esf".to_string(),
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

    (records, has_next)
}

pub fn parse_917_chuzu_page(html: &str, host: &str) -> (Vec<ListingRecord>, bool) {
    let has_next = html.contains(">下一页<") || html.contains("pn2/");
    let Some(main_html) = slice_before_recommendations(html) else {
        return (Vec::new(), false);
    };

    let doc = Html::parse_document(main_html);
    let card_sel = sel("div.list.rel");
    let title_a_sel = sel("p.title a[href]");
    let p_sel = sel("p");
    let hlist_a_sel = sel("p.hlistP a");
    let price_sel = sel("div.moreInfo span.price");

    let now = now_iso();
    let mut records = Vec::new();
    for card in doc.select(&card_sel) {
        let Some(a) = card.select(&title_a_sel).next() else {
            continue;
        };
        let href = a.value().attr("href").unwrap_or("");
        if !href.contains("/chuzu/") {
            continue;
        }
        let abs_url = abs_917_url(href, host);
        let lid = RE_917_ID
            .captures(href)
            .map(|c| format!("917_{}", &c[1]))
            .unwrap_or_else(|| abs_url.clone());

        let title = a
            .value()
            .attr("title")
            .map(clean_text)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| elem_text(a, ""));

        let mut rooms = String::new();
        let mut area_sqm: Option<f64> = None;
        let mut orientation = String::new();
        let mut is_non_residential = false;

        for p in card.select(&p_sel) {
            let pt = elem_text(p, " ");
            if pt.contains("厂房") || pt.contains("仓库") || pt.contains("写字楼") || pt.contains("商铺") || pt.contains("车位") {
                is_non_residential = true;
            }
            if rooms.is_empty() {
                if let Some(c) = RE_ROOMS.captures(&pt) {
                    rooms = c[1].to_string();
                }
            }
            if area_sqm.is_none() && (pt.contains("m²") || pt.contains('㎡') || pt.contains('平')) {
                if let Some(c) = RE_AREA.captures(&pt) {
                    area_sqm = c[1].parse::<f64>().ok();
                }
            }
            if orientation.is_empty() {
                if let Some(c) = RE_ORIENT.captures(&pt) {
                    orientation = c[1].to_string();
                }
            }
        }
        if is_non_residential {
            continue;
        }
        if area_sqm.is_none() {
            if let Some(c) = RE_AREA.captures(&title) {
                area_sqm = c[1].parse::<f64>().ok();
            }
        }

        let mut community_label = String::new();
        for ha in card.select(&hlist_a_sel) {
            let h = ha.value().attr("href").unwrap_or("");
            if h.contains("/chuzu/x") || h.contains("/xiaoqu/") {
                community_label = ha
                    .value()
                    .attr("title")
                    .map(clean_text)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| elem_text(ha, ""));
                if !community_label.is_empty() {
                    break;
                }
            }
        }
        if community_label.is_empty() {
            if let Some(first_a) = card.select(&hlist_a_sel).next() {
                community_label = elem_text(first_a, "");
            }
        }

        let monthly_rent = card
            .select(&price_sel)
            .next()
            .and_then(|el| parse_float(&elem_text(el, "")));
        let rent_per_sqm_month = match (monthly_rent, area_sqm) {
            (Some(mr), Some(ar)) if ar > 0.0 => Some(round_digits(mr / ar, 2)),
            _ => None,
        };

        let card_txt = elem_text(card, " ");
        let is_shared = RENT_SHARED_KEYWORDS
            .iter()
            .any(|k| title.contains(k) || card_txt.contains(k));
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

        records.push(ListingRecord {
            id: None,
            snapshot_id: None,
            community_id: None,
            snapshot_date: None,
            listing_type: "rent".to_string(),
            source: "917fc_zu".to_string(),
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
            url: abs_url,
            captured_at: now.clone(),
        });
    }

    (records, has_next)
}

pub fn parse_917_xiaoqu_page(html: &str, host: &str) -> Vec<Value> {
    let Some(main_html) = slice_before_recommendations(html) else {
        return Vec::new();
    };
    let doc = Html::parse_document(main_html);
    let card_sel = sel("div.hList div.list.rel");
    let name_a_sel = sel("div.title1 a[href]");
    let sell_cnt_sel = sel("a[href*='/sell/x']");
    let rent_cnt_sel = sel("a[href*='/chuzu/x']");
    let danjia_sel = sel("div.xqInfoRight p.danjia");
    let sellhb_sel = sel("div.xqInfoRight p.sellhb");
    let addr_sel = sel("a.iconAdress");
    let region_a_sel = sel("div.aHover a[href*='/xiaoqu/']");

    let mut out = Vec::new();
    for card in doc.select(&card_sel) {
        let Some(a) = card.select(&name_a_sel).next() else {
            continue;
        };
        let name = a
            .value()
            .attr("title")
            .map(clean_text)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| elem_text(a, ""));
        if name.is_empty() {
            continue;
        }
        let href = abs_917_url(a.value().attr("href").unwrap_or(""), host);
        let xq_id = RE_917_ID
            .captures(&href)
            .map(|c| c[1].to_string())
            .unwrap_or_default();

        let esf_count = card
            .select(&sell_cnt_sel)
            .next()
            .and_then(|el| elem_text(el, "").parse::<usize>().ok())
            .unwrap_or(0);
        let rent_count = card
            .select(&rent_cnt_sel)
            .next()
            .and_then(|el| elem_text(el, "").parse::<usize>().ok())
            .unwrap_or(0);

        let benchmark_price = card
            .select(&danjia_sel)
            .next()
            .and_then(|el| parse_float(&elem_text(el, "")));
        let mom_pct = card.select(&sellhb_sel).next().and_then(|el| {
            let txt = elem_text(el, "");
            if txt.contains("持平") {
                return Some(0.0);
            }
            RE_SIGNED_FLOAT
                .captures(&txt)
                .and_then(|c| c[1].parse::<f64>().ok())
        });

        let region_links: Vec<String> = card
            .select(&region_a_sel)
            .filter(|el| !el.value().classes().any(|c| c == "iconAdress"))
            .map(|el| elem_text(el, ""))
            .filter(|s| !s.is_empty())
            .collect();
        let district = region_links.first().cloned().unwrap_or_default();
        let bizcircle = region_links.get(1).cloned().unwrap_or_default();

        let card_txt = elem_text(card, " ");
        let build_year = RE_YEAR
            .captures(&card_txt)
            .map(|c| c[1].to_string())
            .unwrap_or_default();
        let address = card
            .select(&addr_sel)
            .next()
            .map(|el| elem_text(el, ""))
            .unwrap_or_default();

        let esf_hint = if esf_count > 0 || rent_count > 0 {
            format!("在售{esf_count}套 · 在租{rent_count}套")
        } else {
            String::new()
        };

        out.push(json!({
            "source": "917fc",
            "id": xq_id,
            "name": name,
            "district": district,
            "bizcircle": bizcircle,
            "address": address,
            "build_year": build_year,
            "esf_count": esf_count,
            "rent_count": rent_count,
            "esf_hint": esf_hint,
            "benchmark_price_sqm": benchmark_price,
            "benchmark_mom_pct": mom_pct,
            "url": href,
        }));
    }
    out
}

pub struct Fc917Collector {
    http: Arc<PoliteHttpClient>,
    blocked: AtomicBool,
}

impl Fc917Collector {
    pub fn new(http: Arc<PoliteHttpClient>) -> Self {
        Self {
            http,
            blocked: AtomicBool::new(false),
        }
    }

    pub fn is_blocked(&self) -> bool {
        self.blocked.load(Ordering::Relaxed)
    }

    pub fn reset_breakers(&self) {
        self.blocked.store(false, Ordering::Relaxed);
    }

    pub fn fetch_sale_listings(
        &self,
        fc917_code: &str,
        search_keyword: &str,
    ) -> Result<(Vec<ListingRecord>, Value), HttpError> {
        if self.is_blocked() {
            return Err(HttpError::Blocked("917fc circuit breaker open".into()));
        }
        let host = format!("{fc917_code}.917fc.com");
        let kw_q = percent_encode_utf8(search_keyword.trim());
        let mut seen = HashSet::new();
        let mut dedup = Vec::new();
        let mut pages_fetched = 0usize;

        for page in 1..=2 {
            let url = if page == 1 {
                format!("https://{host}/sell/?k={kw_q}")
            } else {
                format!("https://{host}/sell/pn{page}/?k={kw_q}")
            };
            match self.http.get(&url, false) {
                Ok(resp) => {
                    pages_fetched += 1;
                    let (items, has_next) = parse_917_sell_page(&resp.text, &host);
                    let mut added = 0usize;
                    for rec in items {
                        if seen.insert(rec.source_listing_id.clone()) {
                            dedup.push(rec);
                            added += 1;
                        }
                    }
                    if added == 0 || !has_next {
                        break;
                    }
                }
                Err(HttpError::Blocked(msg)) => {
                    self.blocked.store(true, Ordering::Relaxed);
                    return Err(HttpError::Blocked(msg));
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
            "source": "917fc/sell",
            "host": host,
            "pages_fetched": pages_fetched,
            "unique_fetched": dedup.len(),
        });
        Ok((dedup, meta))
    }

    pub fn fetch_rent_listings(
        &self,
        fc917_code: &str,
        search_keyword: &str,
    ) -> Result<(Vec<ListingRecord>, Value), HttpError> {
        if self.is_blocked() {
            return Err(HttpError::Blocked("917fc circuit breaker open".into()));
        }
        let host = format!("{fc917_code}.917fc.com");
        let kw_q = percent_encode_utf8(search_keyword.trim());
        let mut seen = HashSet::new();
        let mut dedup = Vec::new();
        let mut pages_fetched = 0usize;

        for page in 1..=2 {
            // f1 = whole-unit rental (整租)
            let url = if page == 1 {
                format!("https://{host}/chuzu/f1/?k={kw_q}")
            } else {
                format!("https://{host}/chuzu/f1/pn{page}/?k={kw_q}")
            };
            match self.http.get(&url, false) {
                Ok(resp) => {
                    pages_fetched += 1;
                    let (items, has_next) = parse_917_chuzu_page(&resp.text, &host);
                    let mut added = 0usize;
                    for rec in items {
                        if seen.insert(rec.source_listing_id.clone()) {
                            dedup.push(rec);
                            added += 1;
                        }
                    }
                    if added == 0 || !has_next {
                        break;
                    }
                }
                Err(HttpError::Blocked(msg)) => {
                    self.blocked.store(true, Ordering::Relaxed);
                    return Err(HttpError::Blocked(msg));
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
            "source": "917fc/chuzu",
            "host": host,
            "pages_fetched": pages_fetched,
            "unique_fetched": dedup.len(),
        });
        Ok((dedup, meta))
    }

    pub fn search_communities(&self, fc917_code: &str, keyword: &str) -> Result<Vec<Value>, HttpError> {
        if self.is_blocked() {
            return Err(HttpError::Blocked("917fc circuit breaker open".into()));
        }
        let host = format!("{fc917_code}.917fc.com");
        let url = format!(
            "https://{host}/xiaoqu/?k={}",
            percent_encode_utf8(keyword.trim())
        );
        match self.http.get(&url, false) {
            Ok(resp) => Ok(parse_917_xiaoqu_page(&resp.text, &host)),
            Err(HttpError::Blocked(msg)) => {
                self.blocked.store(true, Ordering::Relaxed);
                Err(HttpError::Blocked(msg))
            }
            Err(e) => Err(e),
        }
    }

    pub fn fetch_benchmark(
        &self,
        fc917_code: &str,
        keyword: &str,
    ) -> Result<Option<BenchmarkInfo>, HttpError> {
        let items = self.search_communities(fc917_code, keyword)?;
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
            address: top.get("address").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            build_year: top.get("build_year").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            property_type: String::new(),
            total_households: String::new(),
            property_fee: String::new(),
            benchmark_price_sqm: top.get("benchmark_price_sqm").and_then(|v| v.as_f64()),
            benchmark_mom_pct: top.get("benchmark_mom_pct").and_then(|v| v.as_f64()),
            weekly_price_sqm: None,
            weekly_wow_pct: None,
            bizcircle_price_sqm: None,
            heat_level: String::new(),
            source_url: top.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            source: "917fc".to_string(),
        }))
    }
}
