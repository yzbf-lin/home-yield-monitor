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
static RE_TOTAL_FOUND: Lazy<Regex> = Lazy::new(|| Regex::new(r"共找到\s*(\d+)\s*套").unwrap());
static RE_5I5J_ID: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"/(?:ershoufang|zufang|xiaoqu)/(\d+)\.html").unwrap());
static RE_ROOMS: Lazy<Regex> = Lazy::new(|| Regex::new(r"(\d+室\s*\d*厅?\s*\d*卫?)").unwrap());
static RE_AREA: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(\d+(?:\.\d+)?)\s*(?:㎡|m²|平方米|平米|平)").unwrap());
static RE_ORIENT: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[东西南北]{1,4}$").unwrap());
static RE_YEAR: Lazy<Regex> = Lazy::new(|| Regex::new(r"(\d{4})年").unwrap());
static RE_SALE_CNT: Lazy<Regex> = Lazy::new(|| Regex::new(r"在售\s*(\d+)\s*套").unwrap());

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

fn slice_main_results(html: &str) -> Option<&str> {
    if html.contains("没有找到符合条件") || html.contains("共找到0套房源") {
        return None;
    }
    for marker in ["为你推荐二手房", "为你推荐租房", "为你推荐房源", "猜你喜欢"] {
        if let Some(pos) = html.find(marker) {
            return Some(&html[..pos]);
        }
    }
    Some(html)
}

fn parse_huxing_tokens(el: ElementRef<'_>) -> (String, Option<f64>, String, String) {
    let raw = el.text().collect::<Vec<_>>().join("|");
    let mut rooms = String::new();
    let mut area_sqm: Option<f64> = None;
    let mut orientation = String::new();
    let mut remaining: Vec<String> = Vec::new();

    for seg in raw.split('|') {
        let part = clean_text(seg);
        if part.is_empty() {
            continue;
        }
        if area_sqm.is_none() && (part.contains('㎡') || part.contains("m²") || part.contains('平')) {
            area_sqm = RE_AREA
                .captures(&part)
                .and_then(|c| c[1].parse::<f64>().ok());
        } else if rooms.is_empty() && RE_ROOMS.is_match(&part) {
            rooms = part.replace(' ', "");
        } else if orientation.is_empty() && RE_ORIENT.is_match(&part) {
            orientation = part;
        } else {
            remaining.push(part);
        }
    }
    let community_label = remaining.last().cloned().unwrap_or_default();
    (rooms, area_sqm, orientation, community_label)
}

pub fn parse_5i5j_esf_page(html: &str) -> (Vec<ListingRecord>, usize) {
    let reported_total = RE_TOTAL_FOUND
        .captures(html)
        .and_then(|c| c[1].parse::<usize>().ok())
        .unwrap_or(0);

    let Some(main_html) = slice_main_results(html) else {
        return (Vec::new(), 0);
    };

    let doc = Html::parse_document(main_html);
    let Some(ul) = doc.select(&sel("ul.er_list")).next() else {
        return (Vec::new(), reported_total);
    };

    let li_sel = sel("li");
    let a_sel = sel("a[data-href], a[href]");
    let h3_sel = sel("h3");
    let huxing_sel = sel("p.huxing");
    let price_big_sel = sel("div.price span.price_zong i.i_big");
    let price_zong_sel = sel("div.price span.price_zong");
    let danjia_sel = sel("div.price span.dan_jia");

    let now = now_iso();
    let mut records = Vec::new();
    for li in ul.select(&li_sel) {
        let Some(a) = li.select(&a_sel).next() else {
            continue;
        };
        let href = a
            .value()
            .attr("data-href")
            .or_else(|| a.value().attr("href"))
            .unwrap_or("");
        if !href.contains("/ershoufang/") || !href.contains(".html") {
            continue;
        }
        let abs_url = if href.starts_with("http") {
            href.to_string()
        } else if href.starts_with('/') {
            format!("https://m.5i5j.com{href}")
        } else {
            format!("https://m.5i5j.com/{href}")
        };
        let lid = RE_5I5J_ID
            .captures(&abs_url)
            .map(|c| format!("5i5j_{}", &c[1]))
            .unwrap_or_else(|| abs_url.clone());

        let title = li
            .select(&h3_sel)
            .next()
            .map(|h| elem_text(h, ""))
            .unwrap_or_default();

        let li_text = elem_text(li, " ");
        let prefix80: String = li_text.chars().take(80).collect();
        let excluded_reason = if SALE_EXCLUDE_TITLE_KEYWORDS
            .iter()
            .any(|k| title.contains(k) || prefix80.contains(k))
        {
            "foreclosure".to_string()
        } else {
            String::new()
        };

        let (rooms, mut area_sqm, orientation, community_label) = li
            .select(&huxing_sel)
            .next()
            .map(parse_huxing_tokens)
            .unwrap_or_default();

        if area_sqm.is_none() {
            area_sqm = RE_AREA
                .captures(&title)
                .and_then(|c| c[1].parse::<f64>().ok());
        }

        let mut total_price_wan = li
            .select(&price_big_sel)
            .next()
            .or_else(|| li.select(&price_zong_sel).next())
            .and_then(|el| parse_float(&elem_text(el, "")));
        let mut unit_price_sqm = li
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
            source: "5i5j_esf".to_string(),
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

    (records, reported_total)
}

pub fn parse_5i5j_zu_page(html: &str) -> (Vec<ListingRecord>, usize) {
    let reported_total = RE_TOTAL_FOUND
        .captures(html)
        .and_then(|c| c[1].parse::<usize>().ok())
        .unwrap_or(0);

    let Some(main_html) = slice_main_results(html) else {
        return (Vec::new(), 0);
    };

    let doc = Html::parse_document(main_html);
    let ul = doc
        .select(&sel("ul.er_list.zuf_list"))
        .next()
        .or_else(|| doc.select(&sel("ul.er_list")).next());
    let Some(ul) = ul else {
        return (Vec::new(), reported_total);
    };

    let li_sel = sel("li");
    let a_sel = sel("a[data-href], a[href]");
    let h2_sel = sel("h2");
    let huxing_sel = sel("p.huxing");
    let price_sel = sel("div.zuf-jia p i, div.zuf-jia p");

    let now = now_iso();
    let mut records = Vec::new();
    for li in ul.select(&li_sel) {
        let Some(a) = li.select(&a_sel).next() else {
            continue;
        };
        let href = a
            .value()
            .attr("data-href")
            .or_else(|| a.value().attr("href"))
            .unwrap_or("");
        if !href.contains("/zufang/") || !href.contains(".html") {
            continue;
        }
        let abs_url = if href.starts_with("http") {
            href.to_string()
        } else if href.starts_with('/') {
            format!("https://m.5i5j.com{href}")
        } else {
            format!("https://m.5i5j.com/{href}")
        };
        let lid = RE_5I5J_ID
            .captures(&abs_url)
            .map(|c| format!("5i5j_{}", &c[1]))
            .unwrap_or_else(|| abs_url.clone());

        let title = li
            .select(&h2_sel)
            .next()
            .map(|h| elem_text(h, ""))
            .unwrap_or_default();

        let (rooms, mut area_sqm, orientation, community_label) = li
            .select(&huxing_sel)
            .next()
            .map(parse_huxing_tokens)
            .unwrap_or_default();
        if area_sqm.is_none() {
            area_sqm = RE_AREA
                .captures(&title)
                .and_then(|c| c[1].parse::<f64>().ok());
        }

        let monthly_rent = li
            .select(&price_sel)
            .next()
            .and_then(|el| parse_float(&elem_text(el, "")));
        let rent_per_sqm_month = match (monthly_rent, area_sqm) {
            (Some(mr), Some(ar)) if ar > 0.0 => Some(round_digits(mr / ar, 2)),
            _ => None,
        };

        let is_shared = RENT_SHARED_KEYWORDS.iter().any(|k| title.contains(k));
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
            source: "5i5j_zu".to_string(),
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

    (records, reported_total)
}

pub fn parse_5i5j_xiaoqu_page(html: &str, code: &str) -> Vec<Value> {
    let Some(main_html) = slice_main_results(html) else {
        return Vec::new();
    };
    let doc = Html::parse_document(main_html);
    let con_sel = sel("div.xqimg_con");
    let gz_sel = sel("div.xq_gz");
    let h2_sel = sel("h2");
    let ting_sel = sel("p.ting");
    let sp_sel = sel("p.sp_hui");

    let mut out = Vec::new();
    let mut seen_ids = HashSet::new();
    for con in doc.select(&con_sel) {
        let gz = con.select(&gz_sel).next();
        let name = gz
            .and_then(|g| g.value().attr("data-name"))
            .map(clean_text)
            .filter(|s| !s.is_empty())
            .or_else(|| con.select(&h2_sel).next().map(|h| elem_text(h, "")))
            .unwrap_or_default();
        let xid = gz
            .and_then(|g| g.value().attr("data-id"))
            .unwrap_or("")
            .trim()
            .to_string();
        if name.is_empty() || (!xid.is_empty() && !seen_ids.insert(xid.clone())) {
            continue;
        }
        let benchmark_price = gz
            .and_then(|g| g.value().attr("data-price"))
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|&p| p > 500.0)
            .map(|p| round_digits(p, 0));

        let ting_txt = con
            .select(&ting_sel)
            .next()
            .map(|p| elem_text(p, " "))
            .unwrap_or_default();
        let district = ting_txt
            .split('/')
            .next()
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let build_year = RE_YEAR
            .captures(&ting_txt)
            .map(|c| c[1].to_string())
            .unwrap_or_default();

        let sp_txt = con
            .select(&sp_sel)
            .next()
            .map(|p| elem_text(p, " "))
            .unwrap_or_default();
        let esf_count = RE_SALE_CNT
            .captures(&sp_txt)
            .and_then(|c| c[1].parse::<usize>().ok())
            .unwrap_or(0);

        let url = if !xid.is_empty() {
            format!("https://m.5i5j.com/{code}/xiaoqu/{xid}.html")
        } else {
            String::new()
        };

        out.push(json!({
            "source": "5i5j",
            "id": xid,
            "name": name,
            "district": district,
            "bizcircle": "",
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

pub struct FiveIFiveJCollector {
    http: Arc<PoliteHttpClient>,
    blocked: AtomicBool,
}

impl FiveIFiveJCollector {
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
        code: &str,
        search_keyword: &str,
    ) -> Result<(Vec<ListingRecord>, Value), HttpError> {
        if self.is_blocked() {
            return Err(HttpError::Blocked("5i5j circuit breaker open".into()));
        }
        let kw_q = percent_encode_utf8(search_keyword.trim());
        let mut seen = HashSet::new();
        let mut dedup = Vec::new();
        let mut pages_fetched = 0usize;
        let mut reported_total = 0usize;

        for page in 1..=3 {
            let url = if page == 1 {
                format!("https://m.5i5j.com/{code}/ershoufang/_{kw_q}/")
            } else {
                format!("https://m.5i5j.com/{code}/ershoufang/n{page}/_{kw_q}/")
            };
            match self.http.get(&url, true) {
                Ok(resp) => {
                    pages_fetched += 1;
                    let (items, tot) = parse_5i5j_esf_page(&resp.text);
                    if page == 1 {
                        reported_total = tot;
                    }
                    let mut added = 0usize;
                    for rec in items {
                        if seen.insert(rec.source_listing_id.clone()) {
                            dedup.push(rec);
                            added += 1;
                        }
                    }
                    if added == 0 || (reported_total > 0 && dedup.len() >= reported_total) {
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
            "source": "m.5i5j.com/ershoufang",
            "pages_fetched": pages_fetched,
            "reported_total": reported_total,
            "unique_fetched": dedup.len(),
        });
        Ok((dedup, meta))
    }

    pub fn fetch_rent_listings(
        &self,
        code: &str,
        search_keyword: &str,
    ) -> Result<(Vec<ListingRecord>, Value), HttpError> {
        if self.is_blocked() {
            return Err(HttpError::Blocked("5i5j circuit breaker open".into()));
        }
        let kw_q = percent_encode_utf8(search_keyword.trim());
        let mut seen = HashSet::new();
        let mut dedup = Vec::new();
        let mut pages_fetched = 0usize;
        let mut reported_total = 0usize;

        for page in 1..=3 {
            // u1 = whole-unit rental (整租)
            let url = if page == 1 {
                format!("https://m.5i5j.com/{code}/zufang/u1/_{kw_q}/")
            } else {
                format!("https://m.5i5j.com/{code}/zufang/u1n{page}/_{kw_q}/")
            };
            match self.http.get(&url, true) {
                Ok(resp) => {
                    pages_fetched += 1;
                    let (items, tot) = parse_5i5j_zu_page(&resp.text);
                    if page == 1 {
                        reported_total = tot;
                    }
                    let mut added = 0usize;
                    for rec in items {
                        if seen.insert(rec.source_listing_id.clone()) {
                            dedup.push(rec);
                            added += 1;
                        }
                    }
                    if added == 0 || (reported_total > 0 && dedup.len() >= reported_total) {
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
            "source": "m.5i5j.com/zufang",
            "pages_fetched": pages_fetched,
            "reported_total": reported_total,
            "unique_fetched": dedup.len(),
        });
        Ok((dedup, meta))
    }

    pub fn search_communities(&self, code: &str, keyword: &str) -> Result<Vec<Value>, HttpError> {
        if self.is_blocked() {
            return Err(HttpError::Blocked("5i5j circuit breaker open".into()));
        }
        let url = format!(
            "https://m.5i5j.com/{code}/xiaoqu/_{}/",
            percent_encode_utf8(keyword.trim())
        );
        match self.http.get(&url, true) {
            Ok(resp) => Ok(parse_5i5j_xiaoqu_page(&resp.text, code)),
            Err(HttpError::Blocked(msg)) => {
                self.blocked.store(true, Ordering::Relaxed);
                Err(HttpError::Blocked(msg))
            }
            Err(e) => Err(e),
        }
    }

    pub fn fetch_benchmark(
        &self,
        code: &str,
        keyword: &str,
    ) -> Result<Option<BenchmarkInfo>, HttpError> {
        let items = self.search_communities(code, keyword)?;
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
                !n.is_empty() && (n == kw_norm || n.contains(&kw_norm))
            })
            .or_else(|| items.first());

        let Some(top) = best else {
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
            source: "5i5j".to_string(),
        }))
    }
}
