use crate::analytics::round_digits;
use crate::config::{now_iso, DEFAULT_AREA_BUCKETS, RENT_SHARED_KEYWORDS, SALE_EXCLUDE_TITLE_KEYWORDS};
use crate::http_client::{HttpError, PoliteHttpClient};
use crate::models::{BenchmarkInfo, ListingRecord};
use encoding_rs::GBK;
use once_cell::sync::Lazy;
use regex::Regex;
use scraper::{ElementRef, Html, Selector};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub const DISCOVERY_SUFFIXES: &[&str] = &[
    "公寓小区", "商住小区", "住宅小区", "商住楼", "公寓", "小区", "SOHO", "soho", "住宅", "花园",
];

static RE_WS: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+").unwrap());
static RE_FLOAT: Lazy<Regex> = Lazy::new(|| Regex::new(r"(\d+(?:\.\d+)?)").unwrap());
static RE_ID_COMPOUND: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"/([0-9]+_[0-9]+(?:_[0-9]+)?)\.(?:html?|htm)").unwrap());
static RE_ID_DIGITS: Lazy<Regex> = Lazy::new(|| Regex::new(r"(\d{5,})").unwrap());
static RE_NEWCODE: Lazy<Regex> = Lazy::new(|| Regex::new(r"/(\d+)\.html").unwrap());
static RE_YEAR: Lazy<Regex> = Lazy::new(|| Regex::new(r"(\d{4})年").unwrap());
static RE_YEAR_BUILT: Lazy<Regex> = Lazy::new(|| Regex::new(r"\d{4}年建造").unwrap());
static RE_TITLE_JS: Lazy<Regex> = Lazy::new(|| Regex::new(r"title:\s*'([^'详]+)详情").unwrap());
static RE_REF_PRICE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(\d{3,6})\s*元/(?:㎡|平)\s*比上月\s*([+-]?\d+(?:\.\d+)?)%").unwrap());
static RE_WK_PRICE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(\d{3,6})\s*元/(?:㎡|平)\s*本周挂牌均价").unwrap());
static RE_BIZ_PRICE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"所在商圈[·・]?([^\s]{2,15}).{0,30}?(\d{3,6})\s*元/(?:㎡|平)\s*本月挂牌均价")
        .unwrap()
});
static RE_BUILD_YR: Lazy<Regex> = Lazy::new(|| Regex::new(r"建筑年代\s*(\d{4})").unwrap());
static RE_PROP_TYPE: Lazy<Regex> = Lazy::new(|| Regex::new(r"物业类型\s*([^\s]{2,12})").unwrap());
static RE_HOUSEHOLDS: Lazy<Regex> = Lazy::new(|| Regex::new(r"房屋总数\s*(\d+户)").unwrap());
static RE_PROP_FEE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"物业费\s*([0-9.]+元/㎡[·・]?月)").unwrap());
static RE_ADDR: Lazy<Regex> = Lazy::new(|| Regex::new(r"地址[：:]\s*([^\s]{4,50})").unwrap());
static RE_REGION: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"区域\s*([^\s]{2,10})\s*([^\s]{2,15})").unwrap());
static RE_WOW: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"本小区均价环比上周(上涨|下降|下跌|持平)\s*(\d+(?:\.\d+)?)%").unwrap());
static RE_HEAT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(较高|较低|很高|很低|高|中|低)\s*交易热度").unwrap());
static RE_ROOM_SPAN: Lazy<Regex> = Lazy::new(|| Regex::new(r"\d+室").unwrap());
static RE_ORIENT: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[东西南北]{1,4}(?:向)?$").unwrap());
static RE_TOTAL_PAGES: Lazy<Regex> = Lazy::new(|| Regex::new(r"共(\d+)页").unwrap());
static RE_TITLE_AREA: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(\d+(?:\.\d+)?)\s*(?:㎡|平方米|平米|平)").unwrap());
static RE_DETAIL_AREA1: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(\d+(?:\.\d+)?)\s*(?:㎡|平)\s*面积").unwrap());
static RE_DETAIL_AREA2: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"面积[:：]?\s*(\d+(?:\.\d+)?)\s*(?:㎡|平)").unwrap());
static RE_MOBILE_PRICE1: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(\d+(?:\.\d+)?)\s*\|\s*元/月").unwrap());
static RE_MOBILE_PRICE2: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(\d+(?:\.\d+)?)\s*元/月").unwrap());
static RE_MOBILE_ROOM: Lazy<Regex> = Lazy::new(|| Regex::new(r"(\d+室\d*厅?)").unwrap());
static RE_MOBILE_COMM: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[\p{Han}]{2,8}\s*-\s*([^\s|]{2,30})").unwrap());
static RE_PINGGU_DIST: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"<li[^>]+data-id=['"](\d+)['"][^>]*>([^<]{1,20})</li>"#).unwrap());
static RE_PINGGU_BIZ: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"<li[^>]+data-href=['"]([^'"]*list_pinggu_[^'"]+)['"][^>]*>([^<]{1,24})</li>"#)
        .unwrap()
});
static RE_ESF_COUNT: Lazy<Regex> = Lazy::new(|| Regex::new(r"(\d+)\s*套").unwrap());
static RE_CHART_CITY1: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"pageConfig\.esfCityDealChartData1\s*=\s*(\{[^;]+\})").unwrap());
static RE_CHART_AREA1: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"pageConfig\.areaChartData1\s*=\s*(\{[^;]+\})").unwrap());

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

fn abs_fang_url(href: &str, default_host: &str) -> String {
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
        return format!("https://{default_host}{href}");
    }
    format!("https://{default_host}/{href}")
}

pub fn percent_encode_utf8(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

pub fn encode_gbk_url(text: &str) -> String {
    let (bytes, _, _) = GBK.encode(text);
    let mut out = String::with_capacity(bytes.len() * 3);
    for &b in bytes.as_ref() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn extract_id_from_href(href: &str) -> String {
    if let Some(c) = RE_ID_COMPOUND.captures(href) {
        return c[1].to_string();
    }
    if let Some(c) = RE_ID_DIGITS.captures(href) {
        return c[1].to_string();
    }
    href.to_string()
}

fn sel(s: &str) -> Selector {
    Selector::parse(s).unwrap()
}

fn parse_fangjia_chart_series(html: &str, is_city: bool) -> Vec<(String, f64, Option<i64>)> {
    let re = if is_city {
        &RE_CHART_CITY1
    } else {
        &RE_CHART_AREA1
    };
    let Some(cap) = re.captures(html) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<Value>(&cap[1]) else {
        return Vec::new();
    };
    let xs = val.get("x").and_then(|v| v.as_array());
    let y1s = val.get("y1").and_then(|v| v.as_array());
    let y2s = val.get("y2").and_then(|v| v.as_array());
    let (Some(xs), Some(y1s)) = (xs, y1s) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for (i, x_val) in xs.iter().enumerate() {
        let Some(raw_m) = x_val.as_str() else {
            continue;
        };
        let Some(price) = y1s.get(i).and_then(|v| v.as_f64()) else {
            continue;
        };
        if price <= 0.0 {
            continue;
        }
        let ym = if raw_m.len() == 5 && raw_m.chars().nth(2) == Some('-') {
            format!("20{raw_m}")
        } else {
            raw_m.to_string()
        };
        let deals = y2s
            .and_then(|arr| arr.get(i))
            .and_then(|v| v.as_i64())
            .filter(|&n| n > 0);
        out.push((ym, price, deals));
    }
    out
}

pub fn parse_fang_xiaoqu_search(html: &str) -> Vec<Value> {
    let doc = Html::parse_document(html);
    let ul_sel = sel("ul#houselist");
    let Some(ul) = doc.select(&ul_sel).next() else {
        return Vec::new();
    };

    let a_sel = sel("a[href]");
    let h3_sel = sel("h3");
    let intro_sel = sel("p.x-intro");
    let span_sel = sel("span");
    let p_sel = sel("p");
    let price_sel = sel("div.price");
    let em_sel = sel("em");

    let mut results = Vec::new();
    for child in ul.children() {
        let Some(li) = ElementRef::wrap(child) else {
            continue;
        };
        if li.value().name() != "li" {
            continue;
        }
        let Some(a) = li.select(&a_sel).next() else {
            continue;
        };
        let href = abs_fang_url(a.value().attr("href").unwrap_or(""), "m.fang.com");
        if !href.contains("/xiaoqu/") {
            continue;
        }

        let mut newcode = String::new();
        if let Some(data_bg) = li.value().attr("data-bg") {
            if let Ok(v) = serde_json::from_str::<Value>(data_bg) {
                if let Some(nc) = v.get("newcode") {
                    newcode = match nc {
                        Value::String(s) => s.clone(),
                        Value::Number(n) => n.to_string(),
                        _ => String::new(),
                    };
                }
            }
        }
        if newcode.is_empty() {
            if let Some(c) = RE_NEWCODE.captures(&href) {
                newcode = c[1].to_string();
            }
        }

        let name = li
            .select(&h3_sel)
            .next()
            .map(|h| elem_text(h, ""))
            .unwrap_or_default();
        if name.is_empty()
            || newcode.is_empty()
            || name.contains("下载")
            || name.to_uppercase().contains("APP")
        {
            continue;
        }

        let mut district = String::new();
        let mut bizcircle = String::new();
        if let Some(intro) = li.select(&intro_sel).next() {
            let spans: Vec<ElementRef<'_>> = intro
                .select(&span_sel)
                .filter(|s| !s.value().classes().any(|c| c == "ico-star"))
                .collect();
            if let Some(last_sp) = spans.last() {
                let loc = elem_text(*last_sp, "");
                if let Some((d, b)) = loc.split_once('-') {
                    district = d.trim().to_string();
                    bizcircle = b.trim().to_string();
                } else {
                    district = loc;
                }
            }
        }

        let mut property_type = String::new();
        let mut build_year = String::new();
        let mut esf_hint = String::new();
        for p in li.select(&p_sel) {
            if p.value().classes().any(|c| c == "x-intro") {
                continue;
            }
            let txt = elem_text(p, "");
            if p.value().classes().any(|c| c == "fc") {
                esf_hint = txt;
            } else if txt.contains("年建造")
                || ["住宅", "别墅", "商住", "写字楼", "公寓"]
                    .iter()
                    .any(|k| txt.contains(k))
            {
                if let Some(c) = RE_YEAR.captures(&txt) {
                    build_year = c[1].to_string();
                }
                property_type = RE_YEAR_BUILT.replace_all(&txt, "").trim().to_string();
            }
        }

        let mut benchmark_price: Option<f64> = None;
        let mut mom_pct: Option<f64> = None;
        if let Some(price_div) = li.select(&price_sel).next() {
            if let Some(em) = price_div.select(&em_sel).next() {
                benchmark_price = parse_float(&elem_text(em, ""));
            }
            for sp in price_div.select(&span_sel) {
                let cls: String = sp.value().classes().collect::<Vec<_>>().join(" ");
                if cls.contains("jt-") {
                    if let Some(val) = parse_float(&elem_text(sp, "")) {
                        mom_pct = Some(if cls.contains("dn") { -val } else { val });
                    }
                }
            }
        }

        let esf_count: usize = RE_ESF_COUNT
            .captures(&esf_hint)
            .and_then(|c| c[1].parse::<usize>().ok())
            .unwrap_or(0);

        results.push(json!({
            "newcode": newcode,
            "name": name,
            "district": district,
            "bizcircle": bizcircle,
            "property_type": property_type,
            "build_year": build_year,
            "esf_hint": esf_hint,
            "esf_count": esf_count,
            "benchmark_price_sqm": benchmark_price,
            "benchmark_mom_pct": mom_pct,
            "url": href,
        }));
    }
    results
}

pub fn parse_fang_xiaoqu_detail(html: &str, newcode: &str, url: &str) -> BenchmarkInfo {
    let doc = Html::parse_document(html);
    let text = elem_text(doc.root_element(), " ");
    let mut info = BenchmarkInfo {
        fang_newcode: newcode.to_string(),
        source_url: url.to_string(),
        source: "fang".to_string(),
        ..Default::default()
    };

    if let Some(h1) = doc.select(&sel("h1")).next() {
        info.community_name = elem_text(h1, "");
    } else if let Some(c) = RE_TITLE_JS.captures(html) {
        info.community_name = c[1].trim().to_string();
    }

    if let Some(c) = RE_REF_PRICE.captures(&text) {
        info.benchmark_price_sqm = c[1].parse::<f64>().ok();
        if let Ok(mut val) = c[2].parse::<f64>() {
            let escaped = regex::escape(&c[2]);
            let pat = format!(r#"(?i)class="([^"]*(?:down|dn|up)[^"]*)"[^>]*>[^<]*{escaped}"#);
            if let Ok(re_arr) = Regex::new(&pat) {
                if let Some(mc) = re_arr.captures(html) {
                    let cls = mc[1].to_lowercase();
                    if cls.contains("dn") || cls.contains("down") {
                        val = -val.abs();
                    }
                }
            }
            info.benchmark_mom_pct = Some(val);
        }
    }

    if let Some(c) = RE_WK_PRICE.captures(&text) {
        info.weekly_price_sqm = c[1].parse::<f64>().ok();
    }
    if let Some(c) = RE_BIZ_PRICE.captures(&text) {
        info.bizcircle = c[1].trim().to_string();
        info.bizcircle_price_sqm = c[2].parse::<f64>().ok();
    }
    if let Some(c) = RE_BUILD_YR.captures(&text) {
        info.build_year = c[1].to_string();
    }
    if let Some(c) = RE_PROP_TYPE.captures(&text) {
        info.property_type = c[1].to_string();
    }
    if let Some(c) = RE_HOUSEHOLDS.captures(&text) {
        info.total_households = c[1].to_string();
    }
    if let Some(c) = RE_PROP_FEE.captures(&text) {
        info.property_fee = c[1].to_string();
    }
    if let Some(c) = RE_ADDR.captures(&text) {
        info.address = c[1].to_string();
    }
    if let Some(c) = RE_REGION.captures(&text) {
        info.district = c[1].to_string();
        if info.bizcircle.is_empty() {
            info.bizcircle = c[2].to_string();
        }
    }
    info
}

pub fn parse_fang_weekreport(html: &str, mut info: BenchmarkInfo) -> BenchmarkInfo {
    let doc = Html::parse_document(html);
    let text = elem_text(doc.root_element(), " ");
    if let Some(c) = RE_WK_PRICE.captures(&text) {
        info.weekly_price_sqm = c[1].parse::<f64>().ok();
    }
    if let Some(c) = RE_WOW.captures(&text) {
        if let Ok(val) = c[2].parse::<f64>() {
            info.weekly_wow_pct = Some(match &c[1] {
                "下降" | "下跌" => -val,
                "持平" => 0.0,
                _ => val,
            });
        }
    }
    if let Some(c) = RE_HEAT.captures(&text) {
        info.heat_level = c[1].to_string();
    }
    info
}

/// Strictly parse ONLY the first `<ul id="content">` so recommended nearby
/// communities in subsequent sections are never mixed in.
pub fn parse_fang_esf_page(html: &str) -> (Vec<ListingRecord>, i64) {
    let doc = Html::parse_document(html);

    let mut total: i64 = 0;
    if let Some(inp) = doc.select(&sel("input[data-id='total']")).next() {
        if let Some(v) = inp.value().attr("value") {
            total = v.trim().parse::<i64>().unwrap_or(0);
        }
    }

    let Some(ul) = doc.select(&sel("ul#content")).next() else {
        return (Vec::new(), total);
    };

    let now = now_iso();
    let a_sel = sel("a[href]");
    let txt_sel = sel("div.txt");
    let h3_sel = sel("h3");
    let p_sel = sel("p");
    let span_sel = sel("span");
    let price_sel = sel("div.price");
    let em_sel = sel("em");
    let del_sel = sel("span.del-price");

    let mut records = Vec::new();
    for child in ul.children() {
        let Some(li) = ElementRef::wrap(child) else {
            continue;
        };
        if li.value().name() != "li" || !li.value().classes().any(|c| c == "listhouse") {
            continue;
        }
        let Some(a) = li.select(&a_sel).next() else {
            continue;
        };
        let href = abs_fang_url(a.value().attr("href").unwrap_or(""), "m.fang.com");
        let lid = extract_id_from_href(&href);

        let Some(txt_div) = li.select(&txt_sel).next() else {
            continue;
        };
        let title = txt_div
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

        let mut area_sqm: Option<f64> = None;
        let mut rooms = String::new();
        let mut orientation = String::new();
        let mut community_label = String::new();

        if let Some(meta_p) = txt_div.select(&p_sel).next() {
            let mut remaining = Vec::new();
            for sp_el in meta_p.select(&span_sel) {
                let sp = elem_text(sp_el, "");
                if sp.is_empty() {
                    continue;
                }
                if sp.contains('㎡') || sp.contains("平米") || sp.contains("平方") {
                    area_sqm = parse_float(&sp);
                } else if RE_ROOM_SPAN.is_match(&sp) {
                    rooms = sp;
                } else if RE_ORIENT.is_match(&sp) {
                    orientation = sp;
                } else {
                    remaining.push(sp);
                }
            }
            if let Some(last) = remaining.last() {
                community_label = last.clone();
            }
        }

        let mut total_price_wan: Option<f64> = None;
        let mut unit_price_sqm: Option<f64> = None;
        if let Some(price_div) = txt_div.select(&price_sel).next() {
            if let Some(em) = price_div.select(&em_sel).next() {
                total_price_wan = parse_float(&elem_text(em, ""));
            }
            if let Some(del_p) = price_div.select(&del_sel).next() {
                unit_price_sqm = parse_float(&elem_text(del_p, ""));
            }
        }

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
            source: "fang_esf".to_string(),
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
            url: href,
            captured_at: now.clone(),
        });
    }
    (records, total)
}

pub fn parse_fang_zu_pc_page(html: &str) -> (Vec<ListingRecord>, usize) {
    let doc = Html::parse_document(html);
    let total_pages = RE_TOTAL_PAGES
        .captures(html)
        .and_then(|c| c[1].parse::<usize>().ok())
        .unwrap_or(1);

    let now = now_iso();
    let dl_sel = sel("dl.list");
    let dd_sel = sel("dd.info");
    let title_p_sel = sel("p.title");
    let a_sel = sel("a[href]");
    let font15_sel = sel("p.font15");
    let gray6_sel = sel("p.gray6");
    let price_sel = sel("span.price");

    let mut records = Vec::new();
    for dl in doc.select(&dl_sel) {
        let Some(dd) = dl.select(&dd_sel).next() else {
            continue;
        };
        let a = dd
            .select(&title_p_sel)
            .next()
            .and_then(|tp| tp.select(&a_sel).next())
            .or_else(|| dd.select(&a_sel).next());
        let Some(a) = a else { continue };

        let href = abs_fang_url(a.value().attr("href").unwrap_or(""), "zu.fang.com");
        let lid = extract_id_from_href(&href);
        let title = a
            .value()
            .attr("title")
            .map(clean_text)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| elem_text(a, ""));

        let mut rent_mode = String::new();
        let mut rooms = String::new();
        let mut area_sqm: Option<f64> = None;
        let mut orientation = String::new();

        if let Some(f15) = dd.select(&font15_sel).next() {
            let raw = f15.text().collect::<Vec<_>>().join("|");
            for part_raw in raw.split('|') {
                let part = clean_text(part_raw);
                if part.is_empty() {
                    continue;
                }
                if part.contains("合租") {
                    rent_mode = "合租".to_string();
                } else if part.contains("整租") {
                    rent_mode = "整租".to_string();
                } else if part.contains('㎡') || part.contains('平') {
                    area_sqm = parse_float(&part);
                } else if RE_ROOM_SPAN.is_match(&part) {
                    rooms = part;
                } else if part.starts_with('朝') || RE_ORIENT.is_match(&part) {
                    orientation = part.trim_start_matches('朝').to_string();
                }
            }
        }

        if area_sqm.is_none() {
            if let Some(c) = RE_TITLE_AREA.captures(&title) {
                area_sqm = c[1].parse::<f64>().ok();
            }
        }

        let mut community_label = String::new();
        if let Some(g6) = dd.select(&gray6_sel).next() {
            let a_texts: Vec<String> = g6
                .select(&sel("a"))
                .map(|x| elem_text(x, ""))
                .filter(|s| !s.is_empty())
                .collect();
            if let Some(last) = a_texts.last() {
                community_label = last.clone();
            }
        }

        let monthly_rent = dd
            .select(&price_sel)
            .next()
            .and_then(|sp| parse_float(&elem_text(sp, "")));

        let rent_per_sqm_month = match (monthly_rent, area_sqm) {
            (Some(mr), Some(ar)) if ar > 0.0 => Some(round_digits(mr / ar, 2)),
            _ => None,
        };

        let mut excluded_reason = String::new();
        if rent_mode == "合租" || RENT_SHARED_KEYWORDS.iter().any(|k| title.contains(k)) {
            excluded_reason = "shared_rent".to_string();
            rent_mode = "合租".to_string();
        }
        if rent_mode.is_empty() {
            rent_mode = "整租".to_string();
        }

        records.push(ListingRecord {
            id: None,
            snapshot_id: None,
            community_id: None,
            snapshot_date: None,
            listing_type: "rent".to_string(),
            source: "fang_zu".to_string(),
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
            url: href,
            captured_at: now.clone(),
        });
    }
    (records, total_pages)
}

pub fn parse_fang_zf_mobile_detail_area(html: &str) -> Option<f64> {
    let doc = Html::parse_document(html);
    let text = elem_text(doc.root_element(), " ");
    if let Some(c) = RE_DETAIL_AREA1.captures(&text) {
        return c[1].parse::<f64>().ok();
    }
    if let Some(c) = RE_DETAIL_AREA2.captures(&text) {
        return c[1].parse::<f64>().ok();
    }
    None
}

pub fn parse_fang_zf_mobile_page(html: &str) -> Vec<ListingRecord> {
    let doc = Html::parse_document(html);
    let sec = doc
        .select(&sel("section"))
        .find(|s| s.value().classes().any(|c| c.contains("houseList2")));
    let Some(sec) = sec else {
        return Vec::new();
    };

    let reported_total: Option<usize> = doc
        .select(&sel("input[data-id='total']"))
        .next()
        .and_then(|i| i.value().attr("value"))
        .and_then(|v| v.trim().parse::<usize>().ok());

    let now = now_iso();
    let li_sel = sel("li");
    let a_sel = sel("a[href]");
    let txt_sel = sel("div.txt");
    let h3_sel = sel("h3");
    let em_sel = sel("div.price em");

    let mut records = Vec::new();
    for li in sec.select(&li_sel) {
        let Some(a) = li.select(&a_sel).next() else {
            continue;
        };
        let href = a.value().attr("href").unwrap_or("");
        if href.contains("javascript:") || !href.contains("/zf/") {
            continue;
        }
        let abs_url = abs_fang_url(href, "m.fang.com");
        let lid = extract_id_from_href(&abs_url);

        let txt_el = li.select(&txt_sel).next().unwrap_or(li);
        let txt = elem_text(txt_el, " | ");
        let title = li
            .select(&h3_sel)
            .next()
            .map(|h| elem_text(h, ""))
            .unwrap_or_default();

        let mut monthly_rent = li
            .select(&em_sel)
            .next()
            .and_then(|em| parse_float(&elem_text(em, "")));
        if monthly_rent.is_none() {
            monthly_rent = RE_MOBILE_PRICE1
                .captures(&txt)
                .or_else(|| RE_MOBILE_PRICE2.captures(&txt))
                .and_then(|c| c[1].parse::<f64>().ok());
        }

        let area_sqm = RE_TITLE_AREA
            .captures(&title)
            .and_then(|c| c[1].parse::<f64>().ok());
        let rooms = RE_MOBILE_ROOM
            .captures(&txt)
            .map(|c| c[1].to_string())
            .unwrap_or_default();

        let rent_mode = if RENT_SHARED_KEYWORDS.iter().any(|k| txt.contains(k)) {
            "合租"
        } else {
            "整租"
        };
        let excluded_reason = if rent_mode == "合租" {
            "shared_rent".to_string()
        } else {
            String::new()
        };

        let community_label = RE_MOBILE_COMM
            .captures(&txt)
            .map(|c| c[1].trim().to_string())
            .unwrap_or_default();

        let rent_per_sqm_month = match (monthly_rent, area_sqm) {
            (Some(mr), Some(ar)) if ar > 0.0 => Some(round_digits(mr / ar, 2)),
            _ => None,
        };

        records.push(ListingRecord {
            id: None,
            snapshot_id: None,
            community_id: None,
            snapshot_date: None,
            listing_type: "rent".to_string(),
            source: "fang_zf".to_string(),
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

        if let Some(rt) = reported_total {
            if rt > 0 && records.len() >= rt {
                break;
            }
        }
    }
    records
}

pub struct FangCollector {
    http: Arc<PoliteHttpClient>,
    zu_pc_blocked: AtomicBool,
    mobile_blocked: AtomicBool,
}

impl FangCollector {
    pub fn new(http: Arc<PoliteHttpClient>) -> Self {
        Self {
            http,
            zu_pc_blocked: AtomicBool::new(false),
            mobile_blocked: AtomicBool::new(false),
        }
    }

    pub fn is_zu_pc_blocked(&self) -> bool {
        self.zu_pc_blocked.load(Ordering::Relaxed)
    }

    pub fn is_mobile_blocked(&self) -> bool {
        self.mobile_blocked.load(Ordering::Relaxed)
    }

    pub fn reset_breakers(&self) {
        self.zu_pc_blocked.store(false, Ordering::Relaxed);
        self.mobile_blocked.store(false, Ordering::Relaxed);
    }

    pub fn search_communities(&self, city_code: &str, keyword: &str) -> Result<Vec<Value>, HttpError> {
        let stripped = keyword.trim();
        let mut candidates = vec![stripped.to_string()];
        for suf in DISCOVERY_SUFFIXES {
            if let Some(stem) = stripped.strip_suffix(suf) {
                let cand = stem.trim().to_string();
                if cand.chars().count() >= 2 && !candidates.contains(&cand) {
                    candidates.push(cand);
                }
            }
        }
        if stripped.chars().count() >= 4 {
            let prefix: String = stripped.chars().take(4).collect();
            if !candidates.contains(&prefix) {
                candidates.push(prefix);
            }
        }

        for q in candidates {
            if q.is_empty() {
                continue;
            }
            let url = format!(
                "https://m.fang.com/fangjia/{city_code}_list_pinggu/?keyword={}",
                percent_encode_utf8(&q)
            );
            let resp = self.http.get(&url, true)?;
            let mut items = parse_fang_xiaoqu_search(&resp.text);
            if !items.is_empty() {
                for it in &mut items {
                    if let Some(obj) = it.as_object_mut() {
                        obj.insert("matched_query".to_string(), json!(q));
                    }
                }
                return Ok(items);
            }
        }
        Ok(Vec::new())
    }

    pub fn discover_district_hot_communities(
        &self,
        city_code: &str,
        district_query: &str,
        limit: usize,
    ) -> Result<Vec<Value>, HttpError> {
        let target_limit = limit.clamp(1, 60);
        let q_raw = district_query.trim();
        let q_norm = q_raw
            .trim_end_matches('区')
            .trim_end_matches('县')
            .trim_end_matches('市')
            .trim();

        let root_url = format!("https://m.fang.com/fangjia/{city_code}_list_pinggu/");
        let root_resp = self.http.get(&root_url, true)?;
        let root_html = &root_resp.text;

        let mut dist_urls: Vec<(String, String)> = Vec::new();
        for cap in RE_PINGGU_DIST.captures_iter(root_html) {
            let id = cap[1].trim();
            let name = clean_text(&cap[2]);
            if !name.is_empty() && name != "不限" {
                dist_urls.push((
                    name,
                    format!("https://m.fang.com/fangjia/{city_code}_list_pinggu_{id}/"),
                ));
            }
        }
        let mut biz_urls: Vec<(String, String)> = Vec::new();
        for cap in RE_PINGGU_BIZ.captures_iter(root_html) {
            let href = cap[1].trim();
            let name = clean_text(&cap[2]);
            if !name.is_empty() && name != "不限" {
                let abs = if href.starts_with("http") {
                    href.to_string()
                } else if href.starts_with("//") {
                    format!("https:{href}")
                } else {
                    format!("https://m.fang.com{href}")
                };
                biz_urls.push((name, abs));
            }
        }

        // Resolve target base URLs
        let mut seed_urls: Vec<String> = Vec::new();
        if city_code == "fz" && q_raw.contains("高新") {
            // Fang's Fuzhou 高新区 tag (16764_30170) is empty; real Gaoxin projects live in these core bizcircles
            let gxq_biz = ["南屿", "乌龙江大道", "大学城", "上街"];
            for target_b in gxq_biz {
                if let Some((_, u)) = biz_urls.iter().find(|(n, _)| n == target_b) {
                    seed_urls.push(u.clone());
                }
            }
        } else if q_norm.is_empty() || q_raw == "全部" || q_raw == "全城" {
            seed_urls.push(root_url.clone());
        } else {
            if let Some((_, u)) = dist_urls.iter().find(|(n, _)| {
                let nn = n.trim_end_matches('区').trim_end_matches('县').trim_end_matches('市');
                n == q_raw || nn == q_norm
            }) {
                seed_urls.push(u.clone());
            } else if let Some((_, u)) = biz_urls.iter().find(|(n, _)| {
                let nn = n.trim_end_matches('区').trim_end_matches('镇');
                n == q_raw || nn == q_norm || n.contains(q_norm)
            }) {
                seed_urls.push(u.clone());
            }
        }

        let mut collected: Vec<Value> = Vec::new();
        let mut seen_codes: HashSet<String> = HashSet::new();
        let mut seen_names: HashSet<String> = HashSet::new();

        let push_items = |items: Vec<Value>,
                          collected: &mut Vec<Value>,
                          seen_codes: &mut HashSet<String>,
                          seen_names: &mut HashSet<String>| {
            for mut it in items {
                let code = it
                    .get("newcode")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let name = it
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if name.is_empty() || code.is_empty() {
                    continue;
                }
                if seen_codes.contains(&code) || seen_names.contains(&name) {
                    continue;
                }
                // Skip pure parking/office/villa-only noise when building hot residential/apartment pool
                let ptype = it
                    .get("property_type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if ptype.contains("写字楼") || ptype.contains("商铺") || ptype.contains("车库") {
                    continue;
                }
                if !q_raw.is_empty() && q_raw != "全部" && q_raw != "全城" {
                    if let Some(obj) = it.as_object_mut() {
                        obj.insert("target_district".to_string(), json!(q_raw));
                    }
                }
                seen_codes.insert(code);
                seen_names.insert(name);
                collected.push(it);
            }
        };

        if !seed_urls.is_empty() {
            let max_pages: usize = if seed_urls.len() > 1 {
                ((target_limit / (seed_urls.len() * 6)) + 2).clamp(2, 4)
            } else {
                ((target_limit / 8) + 2).clamp(2, 8)
            };

            // Fetch a small buffer (+30%) so we can prefer communities with active listings
            let fetch_cap = target_limit + (target_limit / 3).max(6);
            'outer: for page in 1..=max_pages {
                let mut any_new_this_page = false;
                for base in &seed_urls {
                    let base_slash = if base.ends_with('/') {
                        base.clone()
                    } else {
                        format!("{base}/")
                    };
                    let page_url = if page == 1 {
                        base_slash
                    } else {
                        format!("{base_slash}p{page}/")
                    };
                    let resp = match self.http.get(&page_url, true) {
                        Ok(r) => r,
                        Err(_) => continue,
                    };
                    let before = collected.len();
                    let parsed = parse_fang_xiaoqu_search(&resp.text);
                    push_items(parsed, &mut collected, &mut seen_codes, &mut seen_names);
                    if collected.len() > before {
                        any_new_this_page = true;
                    }
                    if collected.len() >= fetch_cap {
                        break 'outer;
                    }
                }
                if !any_new_this_page {
                    break;
                }
            }
        }

        // Keyword fallback if district/bizcircle wasn't directly listed in Fang's menu
        if collected.is_empty() && !q_raw.is_empty() {
            if let Ok(items) = self.search_communities(city_code, q_raw) {
                push_items(items, &mut collected, &mut seen_codes, &mut seen_names);
            }
        }

        // Prefer communities with active listings while preserving relative popularity rank
        let active_count = collected
            .iter()
            .filter(|v| v.get("esf_count").and_then(|x| x.as_u64()).unwrap_or(0) > 0)
            .count();
        if active_count >= target_limit {
            collected.retain(|v| v.get("esf_count").and_then(|x| x.as_u64()).unwrap_or(0) > 0);
        }

        collected.truncate(target_limit);
        Ok(collected)
    }

    pub fn fetch_market_price_history(
        &self,
        city_code: &str,
        districts: &[String],
    ) -> Result<Vec<(String, String, Vec<(String, f64, Option<i64>)>)>, HttpError> {
        let mut results: Vec<(String, String, Vec<(String, f64, Option<i64>)>)> = Vec::new();

        // 1. Citywide official 12-month secondhand price history
        let city_url = format!("https://m.fang.com/fangjia/{city_code}/");
        if let Ok(resp) = self.http.get(&city_url, true) {
            let pts = parse_fangjia_chart_series(&resp.text, true);
            if !pts.is_empty() {
                results.push((
                    "全城".to_string(),
                    "房天下查房价 · 全城官方月度均价".to_string(),
                    pts,
                ));
            }
        }

        // 2. Discover district id table dynamically from {city_code}_list_pinggu/
        let root_url = format!("https://m.fang.com/fangjia/{city_code}_list_pinggu/");
        let mut dist_ids: Vec<(String, String)> = Vec::new();
        if let Ok(root_resp) = self.http.get(&root_url, true) {
            for cap in RE_PINGGU_DIST.captures_iter(&root_resp.text) {
                let id = cap[1].trim().to_string();
                let name = clean_text(&cap[2]);
                if !name.is_empty() && name != "不限" {
                    dist_ids.push((name, id));
                }
            }
        }

        let mut seen_scopes: HashSet<String> = HashSet::new();
        for raw_dist in districts {
            let dist = raw_dist.trim();
            if dist.is_empty() || dist == "未分区" || !seen_scopes.insert(dist.to_string()) {
                continue;
            }
            if city_code == "fz" && dist.contains("高新") {
                // Fuzhou Gaoxin core bizcircles: 乌龙江大道 (16764_5364) + 南屿 (16764_10863)
                let mut by_ym: std::collections::BTreeMap<String, Vec<f64>> =
                    std::collections::BTreeMap::new();
                for sub in ["16764_5364", "16764_10863"] {
                    let u = format!("https://m.fang.com/fangjia/fz_list_{sub}/");
                    if let Ok(r) = self.http.get(&u, true) {
                        for (ym, price, _) in parse_fangjia_chart_series(&r.text, false) {
                            by_ym.entry(ym).or_default().push(price);
                        }
                    }
                }
                let merged: Vec<(String, f64, Option<i64>)> = by_ym
                    .into_iter()
                    .filter(|(_, vs)| !vs.is_empty())
                    .map(|(ym, vs)| {
                        let avg = vs.iter().sum::<f64>() / vs.len() as f64;
                        (ym, round_digits(avg, 0), None)
                    })
                    .collect();
                if !merged.is_empty() {
                    results.push((
                        dist.to_string(),
                        "房天下查房价 · 乌龙江大道/南屿月度均值".to_string(),
                        merged,
                    ));
                }
                continue;
            }

            let d_norm = dist
                .trim_end_matches('区')
                .trim_end_matches('县')
                .trim_end_matches('市');
            if let Some((_, id)) = dist_ids.iter().find(|(n, _)| {
                let nn = n
                    .trim_end_matches('区')
                    .trim_end_matches('县')
                    .trim_end_matches('市');
                n == dist || nn == d_norm
            }) {
                let u = format!("https://m.fang.com/fangjia/{city_code}_list_{id}/");
                if let Ok(r) = self.http.get(&u, true) {
                    let pts = parse_fangjia_chart_series(&r.text, false);
                    if !pts.is_empty() {
                        results.push((
                            dist.to_string(),
                            format!("房天下查房价 · {dist}官方月度均价"),
                            pts,
                        ));
                    }
                }
            }
        }

        Ok(results)
    }

    pub fn fetch_benchmark(&self, city_code: &str, newcode: &str) -> Result<Option<BenchmarkInfo>, HttpError> {
        if newcode.trim().is_empty() {
            return Ok(None);
        }
        let url = format!("https://m.fang.com/xiaoqu/{city_code}/{newcode}.html");
        let resp = self.http.get(&url, true)?;
        let mut info = parse_fang_xiaoqu_detail(&resp.text, newcode, &url);

        let wk_url = format!("https://m.fang.com/xiaoqu/weekreport/{city_code}/{newcode}.html");
        if let Ok(wk_resp) = self.http.get(&wk_url, true) {
            if wk_resp.status == 200 {
                info = parse_fang_weekreport(&wk_resp.text, info);
            }
        }
        Ok(Some(info))
    }

    pub fn fetch_sale_listings(
        &self,
        city_code: &str,
        search_keyword: &str,
        min_area: Option<f64>,
        max_area: Option<f64>,
    ) -> Result<(Vec<ListingRecord>, Value), HttpError> {
        if self.is_mobile_blocked() {
            return Err(HttpError::Blocked("m.fang.com circuit breaker open".into()));
        }
        let kw_q = percent_encode_utf8(search_keyword.trim());
        let mut seen_ids: HashSet<String> = HashSet::new();
        let mut dedup: Vec<ListingRecord> = Vec::new();
        let mut queries_run: Vec<Value> = Vec::new();

        let mut buckets: Vec<(i32, i32)> = Vec::new();
        if let (Some(mn), Some(mx)) = (min_area, max_area) {
            if (mx - mn) <= 75.0 {
                buckets.push(((mn as i32).max(0), (mx as i32) + 1));
            }
        }
        if buckets.is_empty() {
            let lo_bound = min_area.unwrap_or(0.0);
            let hi_bound = max_area.unwrap_or(999.0);
            for &(b_lo, b_hi) in DEFAULT_AREA_BUCKETS {
                if (b_hi as f64) < lo_bound || (b_lo as f64) > hi_bound {
                    continue;
                }
                let eff_lo = (b_lo as f64).max(lo_bound) as i32;
                let eff_hi = (b_hi as f64).min(hi_bound) as i32;
                if eff_hi > eff_lo {
                    buckets.push((eff_lo, eff_hi));
                }
            }
            if buckets.is_empty() {
                buckets.push((0, 999));
            }
        }

        let fetch_url = |path_seg: &str,
                         label: &str,
                         seen_ids: &mut HashSet<String>,
                         dedup: &mut Vec<ListingRecord>,
                         queries_run: &mut Vec<Value>|
         -> Result<i64, HttpError> {
            let url = format!("https://m.fang.com/esf/{city_code}/{path_seg}?keyword={kw_q}");
            let resp = match self.http.get(&url, true) {
                Ok(r) => r,
                Err(HttpError::Blocked(msg)) => {
                    self.mobile_blocked.store(true, Ordering::Relaxed);
                    return Err(HttpError::Blocked(msg));
                }
                Err(e) => return Err(e),
            };
            let (items, total) = parse_fang_esf_page(&resp.text);
            let ret_len = items.len();
            let mut added = 0usize;
            for rec in items {
                if seen_ids.insert(rec.source_listing_id.clone()) {
                    dedup.push(rec);
                    added += 1;
                }
            }
            queries_run.push(json!({
                "label": label,
                "url": url,
                "returned": ret_len,
                "reported_total": total,
                "added": added,
            }));
            Ok(total)
        };

        if min_area.is_none() && max_area.is_none() {
            let default_tot = fetch_url("", "default", &mut seen_ids, &mut dedup, &mut queries_run)?;
            if default_tot <= 30 && !dedup.is_empty() {
                let meta = json!({
                    "source": "m.fang.com/esf",
                    "queries": queries_run.len(),
                    "reported_total_sum": default_tot,
                    "unique_fetched": dedup.len(),
                    "fast_path": true,
                });
                return Ok((dedup, meta));
            }
        }

        let mut reported_total_sum = 0i64;
        for (lo, hi) in buckets {
            let tot = fetch_url(&format!("a{lo},{hi}/"), &format!("area_{lo}_{hi}"), &mut seen_ids, &mut dedup, &mut queries_run)?;
            reported_total_sum += tot;
            if tot > 30 {
                if (hi - lo) >= 16 {
                    let mid = (lo + hi) / 2;
                    let _ = fetch_url(&format!("a{lo},{mid}/"), &format!("area_{lo}_{mid}"), &mut seen_ids, &mut dedup, &mut queries_run)?;
                    let _ = fetch_url(&format!("a{mid},{hi}/"), &format!("area_{mid}_{hi}"), &mut seen_ids, &mut dedup, &mut queries_run)?;
                } else {
                    let _ = fetch_url(&format!("a{lo},{hi}x10/"), &format!("area_{lo}_{hi}_unit_asc"), &mut seen_ids, &mut dedup, &mut queries_run)?;
                    let _ = fetch_url(&format!("a{lo},{hi}x9/"), &format!("area_{lo}_{hi}_unit_desc"), &mut seen_ids, &mut dedup, &mut queries_run)?;
                }
            }
        }

        if dedup.is_empty() {
            let _ = fetch_url("", "default", &mut seen_ids, &mut dedup, &mut queries_run)?;
        }

        let meta = json!({
            "source": "m.fang.com/esf",
            "queries": queries_run.len(),
            "reported_total_sum": reported_total_sum,
            "unique_fetched": dedup.len(),
        });
        Ok((dedup, meta))
    }

    pub fn fetch_rent_listings(
        &self,
        city_code: &str,
        search_keyword: &str,
    ) -> Result<(Vec<ListingRecord>, Value), HttpError> {
        let max_pages = 3usize;
        let max_mobile_detail_enrich = 16usize;

        let mut seen_ids: HashSet<String> = HashSet::new();
        let mut dedup: Vec<ListingRecord> = Vec::new();
        let mut pages_fetched = 0usize;
        let mut total_pages = 1usize;
        let mut source_used = "zu.fang.com";

        let mut pc_err: Option<HttpError> = None;
        let kw_gbk = encode_gbk_url(search_keyword.trim());
        if !kw_gbk.is_empty() && !self.zu_pc_blocked.load(Ordering::Relaxed) {
            for page in 1..=max_pages {
                let url = format!("https://zu.fang.com/{city_code}/house/i3{page}-kw{kw_gbk}/");
                match self.http.get(&url, false) {
                    Ok(resp) => {
                        let (items, reported_pages) = parse_fang_zu_pc_page(&resp.text);
                        pages_fetched += 1;
                        total_pages = total_pages.max(reported_pages);
                        let mut new_cnt = 0usize;
                        for rec in items {
                            if seen_ids.insert(rec.source_listing_id.clone()) {
                                dedup.push(rec);
                                new_cnt += 1;
                            }
                        }
                        if new_cnt == 0 || page >= reported_pages {
                            break;
                        }
                    }
                    Err(HttpError::Blocked(msg)) => {
                        self.zu_pc_blocked.store(true, Ordering::Relaxed);
                        pc_err = Some(HttpError::Blocked(msg));
                        break;
                    }
                    Err(e) => {
                        pc_err = Some(e);
                        break;
                    }
                }
            }
        }

        let mut detail_enriched = 0usize;
        if dedup.is_empty() {
            if self.is_mobile_blocked() {
                return Err(pc_err.unwrap_or_else(|| {
                    HttpError::Blocked("m.fang.com circuit breaker open".into())
                }));
            }
            source_used = "m.fang.com/zf";
            let kw_utf8 = percent_encode_utf8(search_keyword.trim());
            let url = format!("https://m.fang.com/zf/{city_code}/?keyword={kw_utf8}");
            match self.http.get(&url, true) {
                Ok(resp) => {
                    for rec in parse_fang_zf_mobile_page(&resp.text) {
                        if seen_ids.insert(rec.source_listing_id.clone()) {
                            dedup.push(rec);
                        }
                    }
                    pages_fetched = 1;

                    let kw_norm = search_keyword.trim().replace(['·', ' '], "").to_lowercase();
                    let mut seen_sigs: HashSet<(String, String, i64)> = HashSet::new();
                    for rec in &mut dedup {
                        if detail_enriched >= max_mobile_detail_enrich || self.is_mobile_blocked() {
                            break;
                        }
                        if !rec.excluded_reason.is_empty()
                            || rec.area_sqm.is_some()
                            || rec.monthly_rent.is_none()
                            || rec.url.is_empty()
                        {
                            continue;
                        }
                        let comm_norm = rec.community_label.replace(['·', ' '], "").to_lowercase();
                        if !comm_norm.is_empty() && !kw_norm.is_empty() && !comm_norm.contains(&kw_norm) {
                            continue;
                        }
                        let sig = (
                            comm_norm,
                            rec.rooms.clone(),
                            rec.monthly_rent.unwrap_or(0.0).round() as i64,
                        );
                        if seen_sigs.contains(&sig) {
                            continue;
                        }
                        seen_sigs.insert(sig);
                        match self.http.get(&rec.url, true) {
                            Ok(d_resp) => {
                                if let Some(area) = parse_fang_zf_mobile_detail_area(&d_resp.text) {
                                    if area > 0.0 {
                                        rec.area_sqm = Some(area);
                                        if let Some(mr) = rec.monthly_rent {
                                            rec.rent_per_sqm_month = Some(round_digits(mr / area, 2));
                                        }
                                        detail_enriched += 1;
                                    }
                                }
                            }
                            Err(HttpError::Blocked(_)) => {
                                self.mobile_blocked.store(true, Ordering::Relaxed);
                                break;
                            }
                            Err(_) => {}
                        }
                    }
                }
                Err(HttpError::Blocked(msg)) => {
                    self.mobile_blocked.store(true, Ordering::Relaxed);
                    return Err(HttpError::Blocked(msg));
                }
                Err(e) => {
                    return Err(e);
                }
            }
        }

        let meta = json!({
            "source": source_used,
            "pages_fetched": pages_fetched,
            "total_pages_reported": total_pages,
            "unique_fetched": dedup.len(),
            "mobile_detail_enriched": detail_enriched,
        });
        Ok((dedup, meta))
    }
}
