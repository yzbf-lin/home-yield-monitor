use crate::analytics::{norm_name, round_digits};
use crate::config::{now_iso, RENT_SHARED_KEYWORDS, SALE_EXCLUDE_TITLE_KEYWORDS};
use crate::http_client::{HttpError, PoliteHttpClient};
use crate::models::{BenchmarkInfo, ListingRecord};
use crate::parse_util::{
    abs_url, extract_balanced_json_after, json_id, parse_comma_float, percent_encode_utf8, RE_AREA,
    RE_ROOMS,
};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

const XFL_CHANNEL_SALE: i64 = 94349530167;
const XFL_CHANNEL_RENT: i64 = 94349530177;
const MAX_SPLIT_NEIGHBORHOODS: usize = 2;
const MAX_SALE_PAGES_PER_NID: usize = 6;
const MAX_RENT_PAGES_PER_NID: usize = 10;

struct XingfuliPageSpec<'a> {
    meta_source: &'a str,
    house_type: i64,
    channel_id: i64,
    rental_type: Option<i64>,
    page_size: usize,
    max_pages: usize,
}

fn build_xingfuli_search_url(
    spec: &XingfuliPageSpec<'_>,
    city_id: i64,
    nid: &str,
    offset: usize,
    search_id: Option<&str>,
) -> String {
    let mut url = format!(
        "https://m.xflapp.com/f100/api/search?city_id={city_id}&house_type={}&channel_id={}&neighborhood_id={nid}",
        spec.house_type, spec.channel_id
    );
    if let Some(rt) = spec.rental_type {
        url.push_str(&format!("&rental_type={rt}"));
    }
    url.push_str(&format!("&offset={offset}&count={}", spec.page_size));
    if let Some(sid) = search_id.map(str::trim).filter(|s| !s.is_empty()) {
        url.push_str("&search_id=");
        url.push_str(&percent_encode_utf8(sid));
    }
    url
}

fn extract_search_cursor(
    payload: &Value,
    current_offset: usize,
    page_size: usize,
) -> (Option<String>, usize) {
    let data = payload.get("data").unwrap_or(&Value::Null);
    let sid = data.get("search_id").and_then(|v| match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    });
    let next_offset = data
        .get("offset")
        .and_then(|v| v.as_u64())
        .map(|v| v as usize)
        .filter(|&v| v > current_offset)
        .unwrap_or(current_offset + page_size);
    (sid, next_offset)
}

#[derive(Default)]
struct PaginatedAccum {
    seen: HashSet<String>,
    dedup: Vec<ListingRecord>,
    pages_fetched: usize,
    total_reported: i64,
}

fn collect_neighborhood_pages(
    spec: &XingfuliPageSpec<'_>,
    city_id: i64,
    nid: &str,
    comm_name: &str,
    acc: &mut PaginatedAccum,
    mut fetch_url: impl FnMut(&str) -> Result<String, HttpError>,
    parse_page: &impl Fn(&Value, &str) -> (Vec<ListingRecord>, i64, bool),
) -> Result<(), HttpError> {
    let mut offset = 0usize;
    let mut search_id: Option<String> = None;

    for page in 0..spec.max_pages {
        let url = build_xingfuli_search_url(spec, city_id, nid, offset, search_id.as_deref());
        match fetch_url(&url) {
            Ok(body) => {
                acc.pages_fetched += 1;
                let Ok(payload) = serde_json::from_str::<Value>(&body) else {
                    break;
                };
                let (items, tot, has_more) = parse_page(&payload, comm_name);
                let (resp_sid, next_offset) = extract_search_cursor(&payload, offset, spec.page_size);
                if search_id.is_none() {
                    search_id = resp_sid;
                }
                if page == 0 {
                    acc.total_reported += tot;
                }
                let mut added = 0usize;
                for rec in items {
                    if acc.seen.insert(rec.source_listing_id.clone()) {
                        acc.dedup.push(rec);
                        added += 1;
                    }
                }
                if added == 0 || !has_more {
                    break;
                }
                offset = next_offset;
            }
            Err(HttpError::Blocked(msg)) => {
                return Err(HttpError::Blocked(msg));
            }
            Err(e) => {
                if acc.pages_fetched == 0 {
                    return Err(e);
                }
                break;
            }
        }
    }
    Ok(())
}

type NeighborhoodSuggestion = (String, String, String, String, String);

fn prioritize_exact_neighborhood(hits: &mut [NeighborhoodSuggestion], keyword: &str) {
    let target = norm_name(keyword);
    hits.sort_by_key(|(_, name, ..)| norm_name(name) != target);
}

static RE_ORIENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[东西南北\s]{1,6}$").unwrap());
static RE_CITY_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""current_city_id"\s*:\s*(\d+)"#).unwrap());

fn seed_city_ids() -> HashMap<String, i64> {
    let mut m = HashMap::new();
    for (k, v) in [
        ("fz", 5920),
        ("xm", 7748),
        ("bj", 122),
        ("sh", 499),
        ("gz", 3300),
        ("sz", 786),
        ("hz", 1853),
        ("nj", 1363),
        ("cd", 1083),
    ] {
        m.insert(k.to_string(), v);
    }
    m
}

fn normalize_xingfuli_sale_url(raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    if !(trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with('/'))
    {
        return String::new();
    }
    let full = abs_url(trimmed, "https://m.xflapp.com");
    if let Ok(parsed) = url::Url::parse(&full) {
        if parsed.host_str() == Some("m.xflapp.com") {
            let segs: Vec<&str> = parsed.path().trim_matches('/').split('/').collect();
            if segs.len() == 3 && segs[1] == "ershoufang" && !segs[0].is_empty() {
                let id_clean = segs[2].trim_end_matches(".html");
                if !id_clean.is_empty() {
                    return format!("https://m.xflapp.com/ershoufang/{}-{id_clean}.html", segs[0]);
                }
            }
        }
    }
    full
}

pub fn parse_xingfuli_sale_json(
    payload: &Value,
    fallback_comm_name: &str,
) -> (Vec<ListingRecord>, i64, bool) {
    let data = payload.get("data").unwrap_or(&Value::Null);
    let total = data.get("total").and_then(|v| v.as_i64()).unwrap_or(0);
    let has_more = data
        .get("has_more")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let Some(items) = data.get("items").and_then(|v| v.as_array()) else {
        return (Vec::new(), total, false);
    };

    let now = now_iso();
    let mut seen = HashSet::new();
    let mut records = Vec::new();

    for it in items {
        let raw_url = it.get("url").and_then(|v| v.as_str()).unwrap_or("").trim();
        let gid = json_id(it, "group_id")
            .or_else(|| json_id(it, "id"))
            .unwrap_or_else(|| raw_url.to_string());
        if gid.is_empty() {
            continue;
        }
        let lid = format!("xfl_s_{gid}");
        if !seen.insert(lid.clone()) {
            continue;
        }

        let title = it
            .get("display_title")
            .or_else(|| it.get("title"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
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

        let mut rooms = String::new();
        let mut area_sqm: Option<f64> = None;
        let mut orientation = String::new();
        let mut community_label = String::new();

        if let Some(sub_list) = it.get("display_subtitle_list").and_then(|v| v.as_array()) {
            let mut rest = Vec::new();
            for s in sub_list {
                let part = s.as_str().unwrap_or("").trim();
                if part.is_empty() {
                    continue;
                }
                if area_sqm.is_none()
                    && (part.contains('㎡') || part.contains("m²") || part.contains('平'))
                {
                    area_sqm = RE_AREA
                        .captures(part)
                        .and_then(|c| c[1].parse::<f64>().ok());
                } else if rooms.is_empty() && RE_ROOMS.is_match(part) {
                    rooms = part.replace(' ', "");
                } else if orientation.is_empty() && RE_ORIENT.is_match(part) {
                    orientation = part.replace(' ', "");
                } else {
                    rest.push(part.to_string());
                }
            }
            if fallback_comm_name.trim().is_empty() {
                if let Some(last) = rest.last() {
                    community_label = last.clone();
                }
            }
        }
        if community_label.is_empty() {
            community_label = fallback_comm_name.trim().to_string();
        }
        if rooms.is_empty() {
            if let Some(c) = RE_ROOMS.captures(&title) {
                rooms = c[1].to_string();
            }
        }
        if area_sqm.is_none() {
            area_sqm = RE_AREA
                .captures(&title)
                .and_then(|c| c[1].parse::<f64>().ok());
        }

        let total_price_wan = it
            .get("display_price_number")
            .and_then(|v| match v {
                Value::String(s) => parse_comma_float(s),
                Value::Number(n) => n.as_f64(),
                _ => None,
            })
            .or_else(|| {
                it.get("display_price")
                    .and_then(|v| v.as_str())
                    .and_then(parse_comma_float)
            });

        let mut unit_price_sqm = it
            .get("display_price_per_sqm")
            .and_then(|v| v.as_str())
            .and_then(parse_comma_float);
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

        let url = normalize_xingfuli_sale_url(raw_url);

        records.push(ListingRecord {
            listing_type: "sale".to_string(),
            source: "xingfuli_esf".to_string(),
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

    (records, total, has_more)
}

pub fn parse_xingfuli_rent_json(
    payload: &Value,
    city_code: &str,
    fallback_comm_name: &str,
) -> (Vec<ListingRecord>, i64, bool) {
    let data = payload.get("data").unwrap_or(&Value::Null);
    let total = data.get("total").and_then(|v| v.as_i64()).unwrap_or(0);
    let has_more = data
        .get("has_more")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let Some(items) = data.get("items").and_then(|v| v.as_array()) else {
        return (Vec::new(), total, false);
    };

    let now = now_iso();
    let mut seen = HashSet::new();
    let mut records = Vec::new();

    for it in items {
        let Some(rid) = json_id(it, "id") else {
            continue;
        };
        let lid = format!("xfl_r_{rid}");
        if !seen.insert(lid.clone()) {
            continue;
        }

        let title = it
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if title.is_empty() {
            continue;
        }

        let unit = it
            .get("rent_price_unit")
            .and_then(|v| v.as_str())
            .unwrap_or("元/月");
        if !unit.is_empty() && !unit.contains("月") {
            continue;
        }

        let rental_type = it.get("rental_type").and_then(|v| v.as_i64()).unwrap_or(1);
        let is_shared = rental_type == 2
            || RENT_SHARED_KEYWORDS.iter().any(|k| title.contains(k));
        let excluded_reason = if is_shared {
            "shared_rent".to_string()
        } else {
            String::new()
        };
        let rent_mode = if is_shared { "合租" } else { "整租" };

        let monthly_rent = it.get("rent_price").and_then(|v| match v {
            Value::String(s) => parse_comma_float(s),
            Value::Number(n) => n.as_f64(),
            _ => None,
        });

        let mut rooms = RE_ROOMS
            .captures(&title)
            .map(|c| c[1].to_string())
            .unwrap_or_default();
        let mut area_sqm: Option<f64> = None;
        let mut orientation = String::new();

        if let Some(sub_list) = it.get("display_subtitle_list").and_then(|v| v.as_array()) {
            for s in sub_list {
                let part = s.as_str().unwrap_or("").trim();
                if area_sqm.is_none()
                    && (part.contains('㎡') || part.contains("m²") || part.contains('平'))
                {
                    area_sqm = RE_AREA
                        .captures(part)
                        .and_then(|c| c[1].parse::<f64>().ok());
                } else if rooms.is_empty() && RE_ROOMS.is_match(part) {
                    rooms = part.replace(' ', "");
                } else if orientation.is_empty() && RE_ORIENT.is_match(part) {
                    orientation = part.replace(' ', "");
                }
            }
        }
        if area_sqm.is_none() {
            let sub = it.get("sub_title").and_then(|v| v.as_str()).unwrap_or("");
            area_sqm = RE_AREA
                .captures(sub)
                .or_else(|| RE_AREA.captures(&title))
                .and_then(|c| c[1].parse::<f64>().ok());
        }

        let community_label = title
            .strip_prefix("整租·")
            .or_else(|| title.strip_prefix("合租·"))
            .or_else(|| title.strip_prefix("整租 "))
            .map(|s| s.split_whitespace().next().unwrap_or("").trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| fallback_comm_name.to_string());

        let rent_per_sqm_month = match (monthly_rent, area_sqm) {
            (Some(mr), Some(ar)) if ar > 0.0 => Some(round_digits(mr / ar, 2)),
            _ => None,
        };

        let abs_url = format!("https://m.xflapp.com/zufang/{city_code}-{rid}.html");

        records.push(ListingRecord {
            listing_type: "rent".to_string(),
            source: "xingfuli_zu".to_string(),
            source_listing_id: lid,
            title,
            community_label,
            area_sqm,
            monthly_rent,
            rent_per_sqm_month,
            rooms,
            orientation,
            rent_mode: rent_mode.to_string(),
            excluded_reason,
            url: abs_url,
            captured_at: now.clone(),
            ..Default::default()
        });
    }

    (records, total, has_more)
}

pub fn parse_xingfuli_xiaoqu_detail(html: &str, nid: &str, url: &str) -> Option<BenchmarkInfo> {
    let root = serde_json::from_str::<Value>(extract_balanced_json_after(html, "SSR_DATA")?).ok()?;
    let loaders = root.get("data")?.get("loadersData")?.as_object()?;
    let detail_key = format!("\"@neighborDetail_{nid}\"");
    let nd = loaders
        .get(&detail_key)
        .or_else(|| {
            loaders
                .iter()
                .find(|(k, _)| k.contains("neighborDetail"))
                .map(|(_, v)| v)
        })?
        .get("data")?;

    let ni = nd.get("neighborhood_info").unwrap_or(&Value::Null);
    let price_left = nd
        .get("price_category")
        .and_then(|p| p.get("price_left"))
        .unwrap_or(&Value::Null);
    let price_num = price_left
        .get("price_num")
        .and_then(|v| match v {
            Value::String(s) => parse_comma_float(s),
            Value::Number(n) => n.as_f64(),
            _ => None,
        });

    let mut base_map: HashMap<&str, String> = HashMap::new();
    if let Some(arr) = nd.get("base_info").and_then(|v| v.as_array()) {
        for it in arr {
            let k = it.get("attr").and_then(|v| v.as_str()).unwrap_or("").trim();
            let v = it.get("value").and_then(|v| v.as_str()).unwrap_or("").trim();
            if !k.is_empty() && !v.is_empty() && v != "-" && v != "暂无数据" {
                base_map.insert(k, v.to_string());
            }
        }
    }

    let mut mom_pct: Option<f64> = None;
    let mut deal_count_90d: Option<i64> = None;
    let mut deal_avg_price_sqm: Option<f64> = None;
    if let Some(arr) = nd.get("core_info").and_then(|v| v.as_array()) {
        for it in arr {
            let id_str = it.get("id").and_then(|v| v.as_str()).unwrap_or("");
            if id_str == "avg_month_up" {
                if let Some(v) = it.get("val").and_then(|x| x.as_f64()) {
                    mom_pct = Some(round_digits(v, 2));
                }
            } else if id_str.contains("deal") && id_str.contains("count") {
                if let Some(v) = it.get("val").and_then(|x| x.as_i64()) {
                    if v > 0 {
                        deal_count_90d = Some(v);
                    }
                }
            } else if id_str.contains("deal") && id_str.contains("price") {
                if let Some(v) = it.get("val").and_then(|x| x.as_f64()) {
                    if v > 500.0 {
                        deal_avg_price_sqm = Some(round_digits(v, 0));
                    }
                }
            }
        }
    }
    if mom_pct.is_none() {
        if let Some(tnum) = price_left.get("trend_num").and_then(|v| v.as_str()) {
            if tnum.contains("持平") {
                mom_pct = Some(0.0);
            } else if let Some(val) = parse_comma_float(tnum) {
                let icon = price_left
                    .get("trend_icon_type")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                mom_pct = Some(if icon == 2 { -val.abs() } else { val });
            }
        }
    }

    // Bizcircle latest monthly average price from `price_trend` (stored in fen/sqm -> / 100.0)
    let bizcircle_price_sqm = nd
        .get("price_trend")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|t| t.get("item_type").and_then(|x| x.as_i64()) == Some(1))
                .or_else(|| arr.get(1))
        })
        .and_then(|t| t.get("values").and_then(|v| v.as_array()))
        .and_then(|vals| vals.last())
        .and_then(|last| {
            last.get("Price")
                .or_else(|| last.get("price"))
                .and_then(|v| match v {
                    Value::Number(n) => n.as_f64(),
                    Value::String(s) => parse_comma_float(s),
                    _ => None,
                })
        })
        .map(|raw| if raw > 200_000.0 { round_digits(raw / 100.0, 0) } else { round_digits(raw, 0) })
        .filter(|&p| p > 500.0);

    let comm_name = ni
        .get("name")
        .or_else(|| ni.get("neighborhood_name"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let build_year = base_map
        .get("建造年代")
        .cloned()
        .or_else(|| {
            ni.get("building_years")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_default();
    let total_households = base_map
        .get("总户数")
        .map(|s| if s.ends_with('户') { s.clone() } else { format!("{s}户") })
        .unwrap_or_default();

    let property_rights = base_map
        .get("产权年限")
        .or_else(|| base_map.get("产权性质"))
        .or_else(|| base_map.get("房屋产权"))
        .cloned()
        .unwrap_or_default();
    let plot_ratio = base_map.get("容积率").cloned().unwrap_or_default();

    let parse_coord = |key: &str| -> Option<f64> {
        ni.get(key).and_then(|v| match v {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.trim().parse::<f64>().ok(),
            _ => None,
        })
    };
    let raw_lat = parse_coord("gaode_lat").or_else(|| parse_coord("lat"));
    let raw_lng = parse_coord("gaode_lng").or_else(|| parse_coord("lng"));
    let (latitude, longitude) = match (raw_lat, raw_lng) {
        (Some(lat), Some(lng))
            if (3.0..=54.0).contains(&lat) && (73.0..=136.0).contains(&lng) =>
        {
            (Some(round_digits(lat, 6)), Some(round_digits(lng, 6)))
        }
        _ => (None, None),
    };

    Some(BenchmarkInfo {
        community_name: comm_name,
        district: ni
            .get("district_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        bizcircle: ni
            .get("area_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        address: ni
            .get("address")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        build_year,
        property_type: base_map.get("物业类型").cloned().unwrap_or_default(),
        total_households,
        property_fee: base_map.get("物业费").cloned().unwrap_or_default(),
        property_rights,
        plot_ratio,
        benchmark_price_sqm: price_num,
        benchmark_mom_pct: mom_pct,
        bizcircle_price_sqm,
        deal_count_90d,
        deal_avg_price_sqm,
        source_url: url.to_string(),
        source: "xingfuli".to_string(),
        latitude,
        longitude,
        ..Default::default()
    })
}

pub(crate) struct XingfuliCollector {
    http: Arc<PoliteHttpClient>,
    blocked: AtomicBool,
    city_ids: Mutex<HashMap<String, i64>>,
}

impl XingfuliCollector {
    pub(crate) fn new(http: Arc<PoliteHttpClient>) -> Self {
        Self {
            http,
            blocked: AtomicBool::new(false),
            city_ids: Mutex::new(seed_city_ids()),
        }
    }

    pub(crate) fn is_blocked(&self) -> bool {
        self.blocked.load(Ordering::Relaxed)
    }

    pub(crate) fn reset_breakers(&self) {
        self.blocked.store(false, Ordering::Relaxed);
    }

    fn resolve_city_id(&self, city_code: &str) -> Result<Option<i64>, HttpError> {
        let code = city_code.trim().to_lowercase();
        if code.is_empty() {
            return Ok(None);
        }
        if let Some(&cid) = self
            .city_ids
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&code)
        {
            return Ok(Some(cid));
        }
        if self.is_blocked() {
            return Err(HttpError::Blocked("xingfuli circuit breaker open".into()));
        }
        let url = format!("https://m.xflapp.com/ershoufang/{code}");
        match self.http.get(&url, true) {
            Ok(resp) => {
                if resp.status == 200 {
                    if let Some(cap) = RE_CITY_ID.captures(&resp.text) {
                        if let Ok(cid) = cap[1].parse::<i64>() {
                            self.city_ids
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .insert(code, cid);
                            return Ok(Some(cid));
                        }
                    }
                }
                Ok(None)
            }
            Err(HttpError::Blocked(msg)) => {
                self.blocked.store(true, Ordering::Relaxed);
                Err(HttpError::Blocked(msg))
            }
            Err(e) => Err(e),
        }
    }

    fn suggest_neighborhoods(
        &self,
        city_id: i64,
        keyword: &str,
    ) -> Result<Vec<NeighborhoodSuggestion>, HttpError> {
        let kw_q = percent_encode_utf8(keyword.trim());
        let url = format!(
            "https://m.xflapp.com/f100/api/get_suggestion?city_id={city_id}&house_type=2&source=h5&query={kw_q}"
        );
        let resp = match self.http.get(&url, true) {
            Ok(r) => r,
            Err(HttpError::Blocked(msg)) => {
                self.blocked.store(true, Ordering::Relaxed);
                return Err(HttpError::Blocked(msg));
            }
            Err(e) => return Err(e),
        };
        let Ok(root) = serde_json::from_str::<Value>(&resp.text) else {
            return Ok(Vec::new());
        };
        let Some(arr) = root.get("data").and_then(|v| v.as_array()) else {
            return Ok(Vec::new());
        };

        let kw_norm = norm_name(keyword.trim());
        let mut xiaoqu_hits = Vec::new();
        let mut fallback_hits = Vec::new();
        let mut seen_ids = HashSet::new();

        for item in arr {
            let Some(id) = json_id(item, "id") else {
                continue;
            };
            if !seen_ids.insert(id.clone()) {
                continue;
            }
            let recall_type = item
                .get("recall_type")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .or_else(|| item.get("text").and_then(|v| v.as_str()))
                .unwrap_or("")
                .trim()
                .to_string();
            if name.is_empty() {
                continue;
            }
            let info = item.get("info").unwrap_or(&Value::Null);
            let district = item
                .get("tag")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let biz = info
                .get("area_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let addr = info
                .get("adreess")
                .or_else(|| info.get("address"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();

            let name_norm = norm_name(&name);
            let relevant = kw_norm.is_empty()
                || name_norm.contains(&kw_norm)
                || kw_norm.contains(&name_norm);
            if !relevant {
                continue;
            }
            if recall_type == "小区" {
                xiaoqu_hits.push((id, name, district, biz, addr));
            } else if recall_type == "nh" {
                fallback_hits.push((id, name, district, biz, addr));
            }
        }

        let mut hits = if !xiaoqu_hits.is_empty() {
            xiaoqu_hits
        } else {
            fallback_hits
        };
        prioritize_exact_neighborhood(&mut hits, keyword.trim());
        Ok(hits)
    }

    fn fetch_paginated_listings(
        &self,
        city_code: &str,
        search_keyword: &str,
        spec: XingfuliPageSpec<'_>,
        parse_page: impl Fn(&Value, &str) -> (Vec<ListingRecord>, i64, bool),
    ) -> Result<(Vec<ListingRecord>, Value), HttpError> {
        if self.is_blocked() {
            return Err(HttpError::Blocked("xingfuli circuit breaker open".into()));
        }
        let Some(city_id) = self.resolve_city_id(city_code)? else {
            return Ok((Vec::new(), json!({"source": "m.xflapp.com", "skipped": "city_unresolved"})));
        };
        let nids = self.suggest_neighborhoods(city_id, search_keyword)?;
        if nids.is_empty() {
            return Ok((Vec::new(), json!({"source": "m.xflapp.com/search", "city_id": city_id, "matched_nids": 0})));
        }

        let mut acc = PaginatedAccum::default();

        for (nid, comm_name, _, _, _) in nids.iter().take(MAX_SPLIT_NEIGHBORHOODS) {
            let res = collect_neighborhood_pages(
                &spec,
                city_id,
                nid,
                comm_name,
                &mut acc,
                |url| self.http.get(url, true).map(|resp| resp.text),
                &parse_page,
            );
            if let Err(HttpError::Blocked(msg)) = res {
                self.blocked.store(true, Ordering::Relaxed);
                return Err(HttpError::Blocked(msg));
            }
            res?;
        }

        let meta = json!({
            "source": spec.meta_source,
            "city_id": city_id,
            "matched_nids": nids.len().min(MAX_SPLIT_NEIGHBORHOODS),
            "pages_fetched": acc.pages_fetched,
            "reported_total": acc.total_reported,
            "unique_fetched": acc.dedup.len(),
        });
        Ok((acc.dedup, meta))
    }

    pub(crate) fn fetch_sale_listings(
        &self,
        city_code: &str,
        search_keyword: &str,
    ) -> Result<(Vec<ListingRecord>, Value), HttpError> {
        self.fetch_paginated_listings(
            city_code,
            search_keyword,
            XingfuliPageSpec {
                meta_source: "m.xflapp.com/api/search(sale)",
                house_type: 2,
                channel_id: XFL_CHANNEL_SALE,
                rental_type: None,
                page_size: 30,
                max_pages: MAX_SALE_PAGES_PER_NID,
            },
            parse_xingfuli_sale_json,
        )
    }

    pub(crate) fn fetch_rent_listings(
        &self,
        city_code: &str,
        search_keyword: &str,
    ) -> Result<(Vec<ListingRecord>, Value), HttpError> {
        self.fetch_paginated_listings(
            city_code,
            search_keyword,
            XingfuliPageSpec {
                meta_source: "m.xflapp.com/api/search(rent)",
                house_type: 3,
                channel_id: XFL_CHANNEL_RENT,
                rental_type: Some(1),
                page_size: 20,
                max_pages: MAX_RENT_PAGES_PER_NID,
            },
            |payload, comm_name| parse_xingfuli_rent_json(payload, city_code, comm_name),
        )
    }

    pub(crate) fn search_communities(
        &self,
        city_code: &str,
        keyword: &str,
    ) -> Result<Vec<Value>, HttpError> {
        if self.is_blocked() {
            return Err(HttpError::Blocked("xingfuli circuit breaker open".into()));
        }
        let Some(city_id) = self.resolve_city_id(city_code)? else {
            return Ok(Vec::new());
        };
        let nids = self.suggest_neighborhoods(city_id, keyword)?;
        let out = nids
            .into_iter()
            .take(10)
            .map(|(id, name, district, bizcircle, address)| {
                json!({
                    "source": "xingfuli",
                    "source_label": "幸福里",
                    "id": id,
                    "name": name,
                    "district": district,
                    "bizcircle": bizcircle,
                    "address": address,
                    "matched_query": keyword,
                    "benchmark_price_sqm": Value::Null,
                    "url": format!("https://m.xflapp.com/xiaoqu/{city_code}-{id}.html"),
                })
            })
            .collect();
        Ok(out)
    }

    pub(crate) fn fetch_benchmark_by_url(
        &self,
        url: &str,
    ) -> Result<Option<BenchmarkInfo>, HttpError> {
        if self.is_blocked() {
            return Err(HttpError::Blocked("xingfuli circuit breaker open".into()));
        }
        let trimmed = url.trim();
        if !trimmed.starts_with("https://m.xflapp.com/xiaoqu/") {
            return Ok(None);
        }
        let nid = trimmed
            .rsplit('-')
            .next()
            .unwrap_or("")
            .trim_end_matches(".html");
        match self.http.get(trimmed, true) {
            Ok(resp) => Ok(parse_xingfuli_xiaoqu_detail(&resp.text, nid, trimmed)),
            Err(HttpError::Blocked(msg)) => {
                self.blocked.store(true, Ordering::Relaxed);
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
        if self.is_blocked() {
            return Err(HttpError::Blocked("xingfuli circuit breaker open".into()));
        }
        let Some(city_id) = self.resolve_city_id(city_code)? else {
            return Ok(None);
        };
        let nids = self.suggest_neighborhoods(city_id, keyword)?;
        let Some((nid, comm_name, _, _, _)) = nids.first() else {
            return Ok(None);
        };
        let url = format!("https://m.xflapp.com/xiaoqu/{city_code}-{nid}.html");
        match self.http.get(&url, true) {
            Ok(resp) => {
                let mut bm = parse_xingfuli_xiaoqu_detail(&resp.text, nid, &url);
                if let Some(ref mut info) = bm {
                    if info.community_name.is_empty() {
                        info.community_name = comm_name.clone();
                    }
                }
                Ok(bm)
            }
            Err(HttpError::Blocked(msg)) => {
                self.blocked.store(true, Ordering::Relaxed);
                Err(HttpError::Blocked(msg))
            }
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_neighborhood_precedes_the_split_limit_and_supplies_the_benchmark() {
        let mut hits: Vec<NeighborhoodSuggestion> = ["世欧王庄B区", "世欧王庄A区", "世欧王庄一区"]
            .into_iter()
            .map(|name| (String::new(), name.into(), String::new(), String::new(), String::new()))
            .collect();
        prioritize_exact_neighborhood(&mut hits, "世欧王庄");
        assert_eq!(hits[0].1, "世欧王庄B区");
        prioritize_exact_neighborhood(&mut hits, "世欧王庄一区");
        assert_eq!(hits[0].1, "世欧王庄一区");
        assert_eq!(hits[1].1, "世欧王庄B区");
    }

    #[test]
    fn pagination_forwards_search_id_and_advances_across_all_pages() {
        let spec = XingfuliPageSpec {
            meta_source: "m.xflapp.com/api/search(rent)",
            house_type: 3,
            channel_id: XFL_CHANNEL_RENT,
            rental_type: Some(1),
            page_size: 20,
            max_pages: MAX_RENT_PAGES_PER_NID,
        };
        let mut acc = PaginatedAccum::default();
        let mut requested_urls = Vec::new();
        let expected_sid = "20261208180814670E499B812FAC9C63AF";

        let mk_item = |id: usize| {
            json!({
                "id": format!("{id}"),
                "title": format!("整租·中海寰宇天下SOHO 2室1厅 #{id}"),
                "rent_price": 2200 + (id % 5) * 100,
                "rent_price_unit": "元/月",
                "rental_type": 1,
                "display_subtitle_list": ["43㎡", "2室1厅", "南"]
            })
        };

        let parse = |payload: &Value, comm: &str| parse_xingfuli_rent_json(payload, "fz", comm);
        collect_neighborhood_pages(
            &spec,
            5920,
            "7675936885700575258",
            "中海寰宇天下SOHO",
            &mut acc,
            |url| {
                requested_urls.push(url.to_string());
                let parsed = url::Url::parse(url).unwrap();
                let params: HashMap<String, String> = parsed
                    .query_pairs()
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                let req_off: usize = params.get("offset").and_then(|v| v.parse().ok()).unwrap_or(0);
                let has_valid_sid = params.get("search_id").map(String::as_str) == Some(expected_sid);
                // Replicate Xingfuli's real behavior: without search_id, page > 0 replays page 0.
                let eff_off = if req_off > 0 && has_valid_sid { req_off } else { 0 };
                let (items, ret_off, has_more) = match eff_off {
                    0 => ((1..=20).map(mk_item).collect::<Vec<_>>(), 20, true),
                    20 => ((20..=39).map(mk_item).collect::<Vec<_>>(), 40, true), // 1 overlap at boundary
                    40 => ((40..=59).map(mk_item).collect::<Vec<_>>(), 60, true),
                    60 => ((60..=64).map(mk_item).collect::<Vec<_>>(), 65, false),
                    _ => (Vec::new(), eff_off, false),
                };
                Ok(json!({
                    "data": {
                        "total": 64,
                        "offset": ret_off,
                        "has_more": has_more,
                        "search_id": expected_sid,
                        "items": items
                    }
                })
                .to_string())
            },
            &parse,
        )
        .unwrap();

        assert_eq!(acc.pages_fetched, 4);
        assert_eq!(acc.total_reported, 64);
        assert_eq!(acc.dedup.len(), 64);
        assert!(!requested_urls[0].contains("search_id="));
        assert!(requested_urls[1].contains(&format!("search_id={expected_sid}")));
        assert!(requested_urls[1].contains("offset=20"));
        assert!(requested_urls[3].contains("offset=60"));
    }

    #[test]
    fn extract_search_cursor_guards_non_advancing_offset() {
        let payload = json!({"data": {"search_id": 998877, "offset": 20}});
        let (sid, next) = extract_search_cursor(&payload, 20, 20);
        assert_eq!(sid.as_deref(), Some("998877"));
        assert_eq!(next, 40);
    }

    #[test]
    fn parse_xingfuli_xiaoqu_detail_extracts_gaode_coordinates() {
        let html = r#"<script>window.SSR_DATA = {"data":{"loadersData":{"@neighborDetail_123":{"data":{"neighborhood_info":{"name":"中海寰宇天下","district_name":"闽侯","area_name":"高新区","address":"高新大道1号","gaode_lng":"119.214964","gaode_lat":"26.049046"},"price_category":{"price_left":{"price_num":"15800"}},"base_info":[{"attr":"建造年代","value":"2018年"}]}}}}};</script>"#;
        let bm = parse_xingfuli_xiaoqu_detail(html, "123", "https://m.xflapp.com/xiaoqu/fz-123.html").unwrap();
        assert_eq!(bm.community_name, "中海寰宇天下");
        assert_eq!(bm.address, "高新大道1号");
        assert_eq!(bm.latitude, Some(26.049046));
        assert_eq!(bm.longitude, Some(119.214964));
    }
}
