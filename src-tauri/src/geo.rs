use crate::analytics::{norm_name, round_digits};
use crate::cities::resolve_city;
use crate::config::{now_iso, AppPaths, DESKTOP_UA};
use crate::models::Community;
use crate::parse_util::percent_encode_utf8;
use crate::service::HomeViewerService;
use anyhow::{anyhow, Result};
use reqwest::blocking::Client;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

const DATAV_BASE: &str = "https://geo.datav.aliyun.com/areas_v3/bound";
const TILE_CACHE_TTL_SECS: u64 = 90 * 24 * 3600;
const TILE_MAX_BYTES: usize = 2 * 1024 * 1024;
const TILE_LAYERS: &[&str] = &["street", "satellite", "sat_label"];

static TILE_TMP_SEQ: AtomicU64 = AtomicU64::new(1);
static TILE_HTTP_CLIENT: LazyLock<Client> = LazyLock::new(|| {
    Client::builder()
        .timeout(Duration::from_secs(8))
        .user_agent(DESKTOP_UA)
        .pool_max_idle_per_host(8)
        .build()
        .expect("failed to build tile http client")
});

#[derive(Debug, Clone, Copy)]
pub struct TileLayerSpec {
    pub id: &'static str,
    pub ext: &'static str,
    pub content_type: &'static str,
}

#[derive(Debug, Clone)]
pub struct MapTileResponse {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
    pub cached: bool,
}

pub fn tile_cache_dir(paths: &AppPaths) -> PathBuf {
    paths.data_dir.join("map_tiles")
}

pub fn validate_tile_request(layer: &str, z: u8, x: u32, y: u32) -> Result<TileLayerSpec> {
    let spec = match layer.trim() {
        "street" => TileLayerSpec {
            id: "street",
            ext: "png",
            content_type: "image/png",
        },
        "satellite" => TileLayerSpec {
            id: "satellite",
            ext: "jpg",
            content_type: "image/jpeg",
        },
        "sat_label" => TileLayerSpec {
            id: "sat_label",
            ext: "png",
            content_type: "image/png",
        },
        _ => return Err(anyhow!("不支持的地图瓦片图层: {layer}")),
    };
    if !(3..=18).contains(&z) {
        return Err(anyhow!("缩放级别超出范围: {z}"));
    }
    let max_idx = 1u32 << z;
    if x >= max_idx || y >= max_idx {
        return Err(anyhow!("瓦片坐标超出范围: z={z}, x={x}, y={y}"));
    }
    Ok(spec)
}

pub fn is_valid_image_bytes(ext: &str, bytes: &[u8]) -> bool {
    if bytes.len() < 64 || bytes.len() > TILE_MAX_BYTES {
        return false;
    }
    match ext {
        "png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "jpg" | "jpeg" => bytes.starts_with(&[0xFF, 0xD8, 0xFF]),
        _ => false,
    }
}

fn tile_file_path(root: &Path, spec: TileLayerSpec, z: u8, x: u32, y: u32) -> PathBuf {
    root.join(spec.id)
        .join(z.to_string())
        .join(format!("{x}_{y}.{}", spec.ext))
}

fn upstream_tile_url(spec: TileLayerSpec, z: u8, x: u32, y: u32) -> String {
    let sub = ((x as usize + y as usize) % 4) + 1;
    match spec.id {
        "satellite" => format!(
            "https://webst0{sub}.is.autonavi.com/appmaptile?style=6&x={x}&y={y}&z={z}"
        ),
        "sat_label" => format!(
            "https://webst0{sub}.is.autonavi.com/appmaptile?style=8&x={x}&y={y}&z={z}"
        ),
        _ => format!(
            "https://webrd0{sub}.is.autonavi.com/appmaptile?lang=zh_cn&size=1&scale=1&style=8&x={x}&y={y}&z={z}"
        ),
    }
}

fn write_tile_atomic(dest: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let seq = TILE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dest.with_extension(format!("tmp.{}.{seq}", std::process::id()));
    fs::write(&tmp, bytes)?;
    if let Err(e) = fs::rename(&tmp, dest) {
        let _ = fs::remove_file(&tmp);
        if dest.exists() {
            return Ok(());
        }
        return Err(e.into());
    }
    Ok(())
}

pub fn fetch_or_cache_map_tile(
    paths: &AppPaths,
    layer: &str,
    z: u8,
    x: u32,
    y: u32,
) -> Result<MapTileResponse> {
    let spec = validate_tile_request(layer, z, x, y)?;
    let cache_root = tile_cache_dir(paths);
    let file_path = tile_file_path(&cache_root, spec, z, x, y);

    let mut stale_bytes: Option<Vec<u8>> = None;
    if let Ok(meta) = fs::metadata(&file_path) {
        if meta.is_file() {
            if let Ok(existing) = fs::read(&file_path) {
                if is_valid_image_bytes(spec.ext, &existing) {
                    let is_fresh = meta
                        .modified()
                        .ok()
                        .and_then(|m| SystemTime::now().duration_since(m).ok())
                        .map(|age| age.as_secs() < TILE_CACHE_TTL_SECS)
                        .unwrap_or(true);
                    if is_fresh {
                        return Ok(MapTileResponse {
                            bytes: existing,
                            content_type: spec.content_type,
                            cached: true,
                        });
                    }
                    stale_bytes = Some(existing);
                }
            }
        }
    }

    let url = upstream_tile_url(spec, z, x, y);
    let fetch_res = (|| -> Result<Vec<u8>> {
        let resp = TILE_HTTP_CLIENT.get(&url).send()?;
        if !resp.status().is_success() {
            return Err(anyhow!("瓦片上游返回 HTTP {}", resp.status().as_u16()));
        }
        let body = resp.bytes()?.to_vec();
        if !is_valid_image_bytes(spec.ext, &body) {
            return Err(anyhow!("瓦片响应不是有效图片数据"));
        }
        Ok(body)
    })();

    match fetch_res {
        Ok(bytes) => {
            let _ = write_tile_atomic(&file_path, &bytes);
            Ok(MapTileResponse {
                bytes,
                content_type: spec.content_type,
                cached: false,
            })
        }
        Err(err) => {
            if let Some(bytes) = stale_bytes {
                Ok(MapTileResponse {
                    bytes,
                    content_type: spec.content_type,
                    cached: true,
                })
            } else {
                Err(err)
            }
        }
    }
}

fn scan_tile_dir(dir: &Path) -> (usize, u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return (0, 0);
    };
    let mut count = 0usize;
    let mut total_bytes = 0u64;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let (c, b) = scan_tile_dir(&p);
            count += c;
            total_bytes += b;
        } else if p.is_file() {
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
            if matches!(ext, "png" | "jpg" | "jpeg") {
                count += 1;
                total_bytes += entry.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    (count, total_bytes)
}

pub fn get_tile_cache_stats(paths: &AppPaths) -> Value {
    let root = tile_cache_dir(paths);
    let mut total_count = 0usize;
    let mut total_bytes = 0u64;
    let mut by_layer = serde_json::Map::new();
    for &layer in TILE_LAYERS {
        let (c, b) = scan_tile_dir(&root.join(layer));
        total_count += c;
        total_bytes += b;
        by_layer.insert(layer.to_string(), json!({ "count": c, "bytes": b }));
    }
    json!({
        "cache_dir": root.to_string_lossy(),
        "tile_count": total_count,
        "total_bytes": total_bytes,
        "by_layer": by_layer,
    })
}

pub fn clear_tile_cache(paths: &AppPaths) -> Result<Value> {
    let before = get_tile_cache_stats(paths);
    let root = tile_cache_dir(paths);
    if root.exists() {
        fs::remove_dir_all(&root)?;
    }
    let after = get_tile_cache_stats(paths);
    Ok(json!({
        "ok": true,
        "cleared_tiles": before["tile_count"],
        "cleared_bytes": before["total_bytes"],
        "stats": after,
    }))
}

pub fn is_valid_china_coord(lat: f64, lng: f64) -> bool {
    lat.is_finite()
        && lng.is_finite()
        && (3.0..=54.0).contains(&lat)
        && (73.0..=136.0).contains(&lng)
}

pub fn wgs84_to_gcj02(lng: f64, lat: f64) -> (f64, f64) {
    if !is_valid_china_coord(lat, lng) {
        return (lng, lat);
    }
    const A: f64 = 6_378_245.0;
    const EE: f64 = 0.006_693_421_622_965_943;

    let dx = lng - 105.0;
    let dy = lat - 35.0;

    let mut dlat = -100.0
        + 2.0 * dx
        + 3.0 * dy
        + 0.2 * dy * dy
        + 0.1 * dx * dy
        + 0.2 * dx.abs().sqrt();
    dlat += (20.0 * (6.0 * dx * PI).sin() + 20.0 * (2.0 * dx * PI).sin()) * 2.0 / 3.0;
    dlat += (20.0 * (dy * PI).sin() + 40.0 * (dy / 3.0 * PI).sin()) * 2.0 / 3.0;
    dlat += (160.0 * (dy / 12.0 * PI).sin() + 320.0 * (dy * PI / 30.0).sin()) * 2.0 / 3.0;

    let mut dlng = 300.0
        + dx
        + 2.0 * dy
        + 0.1 * dx * dx
        + 0.1 * dx * dy
        + 0.1 * dx.abs().sqrt();
    dlng += (20.0 * (6.0 * dx * PI).sin() + 20.0 * (2.0 * dx * PI).sin()) * 2.0 / 3.0;
    dlng += (20.0 * (dx * PI).sin() + 40.0 * (dx / 3.0 * PI).sin()) * 2.0 / 3.0;
    dlng += (150.0 * (dx / 12.0 * PI).sin() + 300.0 * (dx / 30.0 * PI).sin()) * 2.0 / 3.0;

    let rad_lat = lat / 180.0 * PI;
    let sin_lat = rad_lat.sin();
    let magic = 1.0 - EE * sin_lat * sin_lat;
    let sqrt_magic = magic.sqrt();
    let adj_lat = (dlat * 180.0) / ((A * (1.0 - EE)) / (magic * sqrt_magic) * PI);
    let adj_lng = (dlng * 180.0) / (A / sqrt_magic * rad_lat.cos() * PI);

    (round_digits(lng + adj_lng, 6), round_digits(lat + adj_lat, 6))
}

pub fn haversine_km(lat1: f64, lng1: f64, lat2: f64, lng2: f64) -> f64 {
    const R: f64 = 6371.0;
    let dlat = (lat2 - lat1).to_radians();
    let dlng = (lng2 - lng1).to_radians();
    let a = (dlat / 2.0).sin().powi(2)
        + lat1.to_radians().cos() * lat2.to_radians().cos() * (dlng / 2.0).sin().powi(2);
    2.0 * R * a.sqrt().asin()
}

pub fn province_adcode(province: &str) -> Option<&'static str> {
    let p = province.trim();
    const MAP: &[(&str, &str)] = &[
        ("北京", "110000"),
        ("天津", "120000"),
        ("河北", "130000"),
        ("山西", "140000"),
        ("内蒙古", "150000"),
        ("辽宁", "210000"),
        ("吉林", "220000"),
        ("黑龙江", "230000"),
        ("上海", "310000"),
        ("江苏", "320000"),
        ("浙江", "330000"),
        ("安徽", "340000"),
        ("福建", "350000"),
        ("江西", "360000"),
        ("山东", "370000"),
        ("河南", "410000"),
        ("湖北", "420000"),
        ("湖南", "430000"),
        ("广东", "440000"),
        ("广西", "450000"),
        ("海南", "460000"),
        ("重庆", "500000"),
        ("四川", "510000"),
        ("贵州", "520000"),
        ("云南", "530000"),
        ("西藏", "540000"),
        ("陕西", "610000"),
        ("甘肃", "620000"),
        ("青海", "630000"),
        ("宁夏", "640000"),
        ("新疆", "650000"),
        ("台湾", "710000"),
        ("香港", "810000"),
        ("澳门", "820000"),
    ];
    for &(name, code) in MAP {
        if p == name || p.starts_with(name) {
            return Some(code);
        }
    }
    None
}

pub fn direct_city_adcode(city: &str) -> Option<&'static str> {
    let c = city.trim().trim_end_matches('市');
    match c {
        "北京" => Some("110000"),
        "天津" => Some("120000"),
        "上海" => Some("310000"),
        "重庆" => Some("500000"),
        "香港" => Some("810000"),
        "澳门" => Some("820000"),
        "台湾" => Some("710000"),
        _ => None,
    }
}

fn strip_admin_suffix(name: &str) -> String {
    let mut s = name.trim().to_string();
    for suf in [
        "特别行政区",
        "自治州",
        "地区",
        "盟",
        "省",
        "市",
        "区",
        "县",
    ] {
        if s.chars().count() > suf.chars().count() + 1 && s.ends_with(suf) {
            s.truncate(s.len() - suf.len());
            break;
        }
    }
    s
}

fn names_match_admin(a: &str, b: &str) -> bool {
    let na = strip_admin_suffix(a);
    let nb = strip_admin_suffix(b);
    !na.is_empty() && !nb.is_empty() && (na == nb || a.trim() == b.trim())
}

fn walk_coords(val: &Value, bounds: &mut [f64; 4]) {
    let Some(arr) = val.as_array() else {
        return;
    };
    if arr.len() >= 2 {
        if let (Some(x), Some(y)) = (arr[0].as_f64(), arr[1].as_f64()) {
            if x.is_finite() && y.is_finite() {
                if x < bounds[0] {
                    bounds[0] = x;
                }
                if y < bounds[1] {
                    bounds[1] = y;
                }
                if x > bounds[2] {
                    bounds[2] = x;
                }
                if y > bounds[3] {
                    bounds[3] = y;
                }
            }
            return;
        }
    }
    for item in arr {
        walk_coords(item, bounds);
    }
}

pub fn compute_geojson_bbox_and_center(geojson: &Value) -> (Vec<f64>, Option<(f64, f64)>) {
    let mut bounds = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    let mut first_urban_center: Option<(f64, f64)> = None;
    let mut fallback_center: Option<(f64, f64)> = None;

    if let Some(features) = geojson.get("features").and_then(Value::as_array) {
        for feat in features {
            if let Some(geom) = feat.get("geometry") {
                if let Some(coords) = geom.get("coordinates") {
                    walk_coords(coords, &mut bounds);
                }
            }
            if let Some(props) = feat.get("properties") {
                if let Some(c) = props
                    .get("center")
                    .or_else(|| props.get("centroid"))
                    .and_then(Value::as_array)
                {
                    if c.len() >= 2 {
                        if let (Some(lng), Some(lat)) = (c[0].as_f64(), c[1].as_f64()) {
                            if is_valid_china_coord(lat, lng) {
                                if fallback_center.is_none() {
                                    fallback_center = Some((lng, lat));
                                }
                                let fname = props.get("name").and_then(Value::as_str).unwrap_or("");
                                if first_urban_center.is_none() && fname.ends_with('区') {
                                    first_urban_center = Some((lng, lat));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let bbox = if bounds[0].is_finite()
        && bounds[1].is_finite()
        && bounds[2].is_finite()
        && bounds[3].is_finite()
    {
        vec![
            round_digits(bounds[0], 6),
            round_digits(bounds[1], 6),
            round_digits(bounds[2], 6),
            round_digits(bounds[3], 6),
        ]
    } else {
        Vec::new()
    };

    let center = first_urban_center.or(fallback_center).or_else(|| {
        if bbox.len() == 4 {
            Some((
                round_digits((bbox[0] + bbox[2]) / 2.0, 6),
                round_digits((bbox[1] + bbox[3]) / 2.0, 6),
            ))
        } else {
            None
        }
    });
    (bbox, center)
}

fn fetch_datav_geojson(service: &HomeViewerService, adcode: &str, full: bool) -> Result<Option<Value>> {
    let suffix = if full { "_full" } else { "" };
    let url = format!("{DATAV_BASE}/{adcode}{suffix}.json");
    let resp = service
        .sources
        .http
        .get(&url, false)
        .map_err(|e| anyhow!("{e}"))?;
    if resp.status == 404 {
        return Ok(None);
    }
    if resp.status != 200 {
        return Err(anyhow!("DataV HTTP {} for {adcode}", resp.status));
    }
    let parsed: Value = serde_json::from_str(&resp.text)
        .map_err(|e| anyhow!("解析城市版图 GeoJSON 失败: {e}"))?;
    if parsed
        .get("features")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty())
    {
        Ok(Some(parsed))
    } else {
        Ok(None)
    }
}

fn load_or_fetch_province_geojson(
    service: &HomeViewerService,
    prov_adcode: &str,
    province_name: &str,
) -> Result<Option<Value>> {
    let cache_key = format!("prov:{prov_adcode}");
    if let Ok(Some(cached)) = service.db.get_city_boundary(&cache_key) {
        if let Some(gj) = cached.get("geojson") {
            if gj.get("features").and_then(Value::as_array).is_some_and(|a| !a.is_empty()) {
                return Ok(Some(gj.clone()));
            }
        }
    }
    let Some(gj) = fetch_datav_geojson(service, prov_adcode, true)? else {
        return Ok(None);
    };
    let (bbox, center) = compute_geojson_bbox_and_center(&gj);
    let _ = service.db.upsert_city_boundary(
        &cache_key,
        province_name,
        province_name,
        prov_adcode,
        "province",
        center,
        &bbox,
        &gj,
    );
    Ok(Some(gj))
}

fn find_feature_adcode_and_center(geojson: &Value, target_name: &str) -> Option<(String, Option<(f64, f64)>)> {
    let features = geojson.get("features")?.as_array()?;
    for feat in features {
        let props = feat.get("properties")?;
        let fname = props.get("name").and_then(Value::as_str).unwrap_or("");
        if names_match_admin(fname, target_name) {
            let adcode = match props.get("adcode") {
                Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
                Some(Value::Number(n)) => n.to_string(),
                _ => continue,
            };
            let center = props
                .get("center")
                .and_then(Value::as_array)
                .and_then(|arr| {
                    if arr.len() >= 2 {
                        Some((arr[0].as_f64()?, arr[1].as_f64()?))
                    } else {
                        None
                    }
                })
                .filter(|&(lng, lat)| is_valid_china_coord(lat, lng));
            return Some((adcode, center));
        }
    }
    None
}

pub fn resolve_city_boundary(service: &HomeViewerService, city_query: &str) -> Result<Value> {
    let raw = city_query.trim();
    if raw.is_empty() {
        return Err(anyhow!("请提供城市名称"));
    }
    let city_info = resolve_city(raw);
    let canonical_city = city_info
        .as_ref()
        .map(|c| c.name.clone())
        .unwrap_or_else(|| strip_admin_suffix(raw));
    let province = city_info
        .as_ref()
        .map(|c| c.province.clone())
        .unwrap_or_default();

    let cache_key = format!("city:{canonical_city}");
    if let Ok(Some(mut cached)) = service.db.get_city_boundary(&cache_key) {
        if let Some(obj) = cached.as_object_mut() {
            obj.insert("cached".into(), json!(true));
        }
        return Ok(cached);
    }

    let mut resolved_adcode: Option<String> = direct_city_adcode(&canonical_city).map(str::to_string);
    let mut official_center: Option<(f64, f64)> = None;
    let mut prov_geojson: Option<Value> = None;

    if resolved_adcode.is_none() {
        if let Some(ref ci) = city_info {
            if let Some(id) = ci.lianjia_city_id {
                if (110000..=829999).contains(&id) {
                    resolved_adcode = Some(id.to_string());
                }
            }
        }
    }

    let prov_code = province_adcode(&province).or_else(|| province_adcode(&canonical_city));
    if let Some(pc) = prov_code {
        if resolved_adcode.is_none() || official_center.is_none() {
            if let Ok(Some(pgj)) = load_or_fetch_province_geojson(service, pc, &province) {
                if let Some((code, ctr)) = find_feature_adcode_and_center(&pgj, &canonical_city) {
                    if resolved_adcode.is_none() {
                        resolved_adcode = Some(code);
                    }
                    official_center = ctr;
                }
                prov_geojson = Some(pgj);
            }
        }
    }

    let (adcode, level, geojson) = if let Some(code) = resolved_adcode {
        if let Some(gj) = fetch_datav_geojson(service, &code, true)? {
            (code, "city".to_string(), gj)
        } else if let Some(gj) = fetch_datav_geojson(service, &code, false)? {
            (code, "city_single".to_string(), gj)
        } else if let Some(pgj) = prov_geojson {
            (
                prov_code.unwrap_or(&code).to_string(),
                "province_fallback".to_string(),
                pgj,
            )
        } else {
            return Err(anyhow!("暂未获取到「{canonical_city}」的城市版图数据"));
        }
    } else if let Some(pgj) = prov_geojson {
        (
            prov_code.unwrap_or("100000").to_string(),
            "province_fallback".to_string(),
            pgj,
        )
    } else {
        return Err(anyhow!("暂不支持「{canonical_city}」的城市版图解析"));
    };

    let (bbox, computed_center) = compute_geojson_bbox_and_center(&geojson);
    let center = official_center.or(computed_center);

    let _ = service.db.upsert_city_boundary(
        &cache_key,
        &canonical_city,
        &province,
        &adcode,
        &level,
        center,
        &bbox,
        &geojson,
    );

    Ok(json!({
        "cache_key": cache_key,
        "city": canonical_city,
        "province": province,
        "adcode": adcode,
        "level": level,
        "center": center.map(|(x, y)| json!([x, y])).unwrap_or(Value::Null),
        "bbox": bbox,
        "geojson": geojson,
        "fetched_at": now_iso(),
        "cached": false,
    }))
}

fn geocode_via_nominatim(
    service: &HomeViewerService,
    comm: &Community,
    address_hint: &str,
    city_center: Option<(f64, f64)>,
) -> Option<(f64, f64, String)> {
    let mut queries = Vec::new();
    let city = comm.city.trim();
    let dist = comm.district.trim();
    let kw = comm.search_keyword.trim();
    if !address_hint.trim().is_empty() {
        queries.push(format!("{city} {dist} {}", address_hint.trim()));
    }
    if !kw.is_empty() {
        queries.push(format!("{city} {dist} {kw}"));
        queries.push(format!("{city} {kw}"));
    }

    for q in queries {
        let trimmed = q.trim();
        if trimmed.is_empty() {
            continue;
        }
        let url = format!(
            "https://nominatim.openstreetmap.org/search?format=json&limit=3&countrycodes=cn&q={}",
            percent_encode_utf8(trimmed)
        );
        let Ok(resp) = service.sources.http.get(&url, false) else {
            continue;
        };
        if resp.status != 200 {
            continue;
        }
        let Ok(arr) = serde_json::from_str::<Vec<Value>>(&resp.text) else {
            continue;
        };
        for item in arr {
            let lat = item
                .get("lat")
                .and_then(|v| v.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| v.as_f64()));
            let lng = item
                .get("lon")
                .and_then(|v| v.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| v.as_f64()));
            let (Some(w_lat), Some(w_lng)) = (lat, lng) else {
                continue;
            };
            if !is_valid_china_coord(w_lat, w_lng) {
                continue;
            }
            let (g_lng, g_lat) = wgs84_to_gcj02(w_lng, w_lat);
            if let Some((c_lng, c_lat)) = city_center {
                if haversine_km(g_lat, g_lng, c_lat, c_lng) > 130.0 {
                    continue;
                }
            }
            let disp = item
                .get("display_name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            return Some((g_lat, g_lng, disp));
        }
    }
    None
}

fn compound_group_key(comm: &Community, xfl_url: Option<&str>) -> String {
    if let Some(u) = xfl_url.filter(|s| !s.is_empty()) {
        return format!("xfl:{}:{u}", comm.city);
    }
    if !comm.fang_newcode.trim().is_empty() {
        return format!("fang:{}:{}", comm.city, comm.fang_newcode.trim());
    }
    let kw = norm_name(&comm.search_keyword);
    if !kw.is_empty() {
        return format!("kw:{}:{kw}", comm.city);
    }
    format!("id:{}", comm.id.unwrap_or(0))
}

fn xingfuli_lookup_keyword(comm: &Community) -> String {
    let kw = comm.search_keyword.trim();
    if let [name] = comm.match_keywords.as_slice() {
        let name = name.trim();
        if !name.is_empty() && name == comm.display_name.trim() && (kw.is_empty() || name.starts_with(kw)) {
            return name.to_string();
        }
    }
    if !kw.is_empty() {
        kw.to_string()
    } else {
        comm.display_name.trim().to_string()
    }
}

pub fn geocode_single_community(
    service: &HomeViewerService,
    community_id: i64,
    force: bool,
) -> Result<Value> {
    let comm = service
        .db
        .get_community(community_id)?
        .ok_or_else(|| anyhow!("小区不存在"))?;

    if !force {
        if let (Some(lat), Some(lng)) = (comm.latitude, comm.longitude) {
            if is_valid_china_coord(lat, lng) {
                return Ok(json!({
                    "ok": true,
                    "resolved": false,
                    "cached": true,
                    "source": comm.geo_source,
                    "community": comm,
                }));
            }
        }
    }

    let latest_snap = service
        .db
        .get_snapshots_history(community_id, 1)
        .ok()
        .and_then(|mut v| v.pop());
    let bm_val = latest_snap
        .as_ref()
        .and_then(|s| s.source_meta.get("benchmark"))
        .cloned()
        .unwrap_or(Value::Null);
    let snap_xfl_url = bm_val
        .get("source_url")
        .and_then(Value::as_str)
        .filter(|s| s.starts_with("https://m.xflapp.com/xiaoqu/"))
        .map(str::to_string);
    let snap_addr = bm_val
        .get("address")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let snap_biz = bm_val
        .get("bizcircle")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();

    // 1. Check embedded coordinates inside latest snapshot benchmark
    if !force {
        let bm_lat = bm_val.get("latitude").and_then(Value::as_f64);
        let bm_lng = bm_val.get("longitude").and_then(Value::as_f64);
        if let (Some(lat), Some(lng)) = (bm_lat, bm_lng) {
            if is_valid_china_coord(lat, lng) {
                let updated = service
                    .db
                    .update_community_geo(community_id, Some(lat), Some(lng), "xingfuli", &snap_addr, &snap_biz)?
                    .unwrap_or(comm);
                return Ok(json!({
                    "ok": true,
                    "resolved": true,
                    "cached": false,
                    "source": "xingfuli",
                    "community": updated,
                }));
            }
        }
    }

    // 2. Reuse coordinates from a sibling track of the exact same physical compound in DB
    let all_comms = service.db.list_communities(false)?;
    if !force {
        for other in &all_comms {
            if other.id == comm.id || other.city != comm.city {
                continue;
            }
            let (Some(lat), Some(lng)) = (other.latitude, other.longitude) else {
                continue;
            };
            if !is_valid_china_coord(lat, lng) {
                continue;
            }
            let same_fang =
                !comm.fang_newcode.trim().is_empty() && comm.fang_newcode == other.fang_newcode;
            let same_kw = !comm.search_keyword.trim().is_empty()
                && norm_name(&comm.search_keyword) == norm_name(&other.search_keyword)
                && comm.district == other.district;
            if same_fang || same_kw {
                let addr = if !other.geo_address.is_empty() {
                    other.geo_address.as_str()
                } else {
                    snap_addr.as_str()
                };
                let biz = if !other.geo_bizcircle.is_empty() {
                    other.geo_bizcircle.as_str()
                } else {
                    snap_biz.as_str()
                };
                let src = if other.geo_source.is_empty() {
                    "sibling"
                } else {
                    other.geo_source.as_str()
                };
                let updated = service
                    .db
                    .update_community_geo(community_id, Some(lat), Some(lng), src, addr, biz)?
                    .unwrap_or(comm);
                return Ok(json!({
                    "ok": true,
                    "resolved": true,
                    "cached": true,
                    "source": src,
                    "community": updated,
                }));
            }
        }
    }

    // 3. Fetch directly from Xingfuli xiaoqu URL if already known from latest snapshot
    let mut resolved: Option<(f64, f64, String, String, String)> = None;
    if let Some(ref xurl) = snap_xfl_url {
        if let Ok(Some(bm)) = service.sources.fetch_xingfuli_benchmark_by_url(xurl) {
            if let (Some(lat), Some(lng)) = (bm.latitude, bm.longitude) {
                if is_valid_china_coord(lat, lng) {
                    resolved = Some((
                        lat,
                        lng,
                        "xingfuli".to_string(),
                        if !bm.address.is_empty() { bm.address } else { snap_addr.clone() },
                        if !bm.bizcircle.is_empty() { bm.bizcircle } else { snap_biz.clone() },
                    ));
                }
            }
        }
    }

    // 4. Lookup via Xingfuli suggestion + detail page
    if resolved.is_none() && !comm.city_code.trim().is_empty() {
        let lookup_kw = xingfuli_lookup_keyword(&comm);
        if let Ok(Some(bm)) = service
            .sources
            .fetch_xingfuli_benchmark(&comm.city_code, &lookup_kw)
        {
            if let (Some(lat), Some(lng)) = (bm.latitude, bm.longitude) {
                if is_valid_china_coord(lat, lng) {
                    resolved = Some((
                        lat,
                        lng,
                        "xingfuli".to_string(),
                        if !bm.address.is_empty() { bm.address } else { snap_addr.clone() },
                        if !bm.bizcircle.is_empty() { bm.bizcircle } else { snap_biz.clone() },
                    ));
                }
            }
        }
    }

    // 5. Fallback to OSM Nominatim (WGS-84 -> GCJ-02) with city-distance sanity check
    if resolved.is_none() {
        let city_center = service
            .db
            .get_city_boundary(&format!("city:{}", comm.city))
            .ok()
            .flatten()
            .and_then(|v| {
                let c = v.get("center")?.as_array()?;
                Some((c.first()?.as_f64()?, c.get(1)?.as_f64()?))
            });
        if let Some((lat, lng, _disp)) = geocode_via_nominatim(service, &comm, &snap_addr, city_center) {
            resolved = Some((
                lat,
                lng,
                "nominatim".to_string(),
                snap_addr.clone(),
                snap_biz.clone(),
            ));
        }
    }

    let Some((lat, lng, src, addr, biz)) = resolved else {
        return Ok(json!({
            "ok": false,
            "resolved": false,
            "cached": false,
            "message": format!("暂未检索到「{}」的精确坐标，可在地图上手动点选定位", comm.display_name),
            "community": comm,
        }));
    };

    let updated = service
        .db
        .update_community_geo(community_id, Some(lat), Some(lng), &src, &addr, &biz)?
        .unwrap_or(comm.clone());

    // Propagate to sibling tracks sharing the exact same fang_newcode in the same city
    if !comm.fang_newcode.trim().is_empty() {
        for other in &all_comms {
            if other.id == comm.id
                || other.city != comm.city
                || other.fang_newcode != comm.fang_newcode
                || other.geo_source == "manual"
            {
                continue;
            }
            if other.latitude.is_none() || other.longitude.is_none() {
                if let Some(oid) = other.id {
                    let _ = service
                        .db
                        .update_community_geo(oid, Some(lat), Some(lng), &src, &addr, &biz);
                }
            }
        }
    }

    Ok(json!({
        "ok": true,
        "resolved": true,
        "cached": false,
        "source": src,
        "community": updated,
    }))
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct GeocodeState {
    pub running: bool,
    pub city: String,
    pub total: usize,
    pub completed: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub current_item: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub updated_count: usize,
    pub last_error: Option<String>,
}

pub struct GeocodeCoordinator {
    service: Arc<HomeViewerService>,
    state: Arc<Mutex<GeocodeState>>,
}

impl GeocodeCoordinator {
    pub fn new(service: Arc<HomeViewerService>) -> Self {
        Self {
            service,
            state: Arc::new(Mutex::new(GeocodeState::default())),
        }
    }

    pub fn status(&self) -> GeocodeState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn start_batch(&self, city: Option<String>, force: bool) -> bool {
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.running {
                return false;
            }
            *guard = GeocodeState {
                running: true,
                city: city.clone().unwrap_or_default(),
                started_at: Some(now_iso()),
                current_item: "正在扫描待定位小区…".to_string(),
                ..Default::default()
            };
        }

        let svc = Arc::clone(&self.service);
        let st = Arc::clone(&self.state);
        thread::spawn(move || {
            let run_res = (|| -> Result<()> {
                let all = svc.db.list_communities(false)?;
                let target_city = city.as_deref().map(str::trim).unwrap_or("");
                let candidates: Vec<Community> = all
                    .into_iter()
                    .filter(|c| {
                        if !target_city.is_empty() && c.city.trim() != target_city {
                            return false;
                        }
                        if force {
                            return c.geo_source != "manual";
                        }
                        match (c.latitude, c.longitude) {
                            (Some(lat), Some(lng)) => !is_valid_china_coord(lat, lng),
                            _ => true,
                        }
                    })
                    .collect();

                // Group by physical compound so sibling tracks resolve together
                let mut seen_groups: HashMap<String, Vec<Community>> = HashMap::new();
                let mut order: Vec<String> = Vec::new();
                for c in candidates {
                    let cid = c.id.unwrap_or(0);
                    let xfl_url = svc
                        .db
                        .get_snapshots_history(cid, 1)
                        .ok()
                        .and_then(|mut v| v.pop())
                        .and_then(|s| {
                            s.source_meta
                                .get("benchmark")
                                .and_then(|b| b.get("source_url"))
                                .and_then(Value::as_str)
                                .map(str::to_string)
                        });
                    let gk = compound_group_key(&c, xfl_url.as_deref());
                    if !seen_groups.contains_key(&gk) {
                        order.push(gk.clone());
                    }
                    seen_groups.entry(gk).or_default().push(c);
                }

                let total_items: usize = seen_groups.values().map(Vec::len).sum();
                {
                    let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
                    g.total = total_items;
                }

                let mut resolved_ids: HashSet<i64> = HashSet::new();
                for gk in order {
                    let Some(group) = seen_groups.get(&gk) else {
                        continue;
                    };
                    let Some(lead) = group.first() else {
                        continue;
                    };
                    let Some(lead_id) = lead.id else {
                        continue;
                    };
                    {
                        let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
                        g.current_item = lead.display_name.clone();
                    }

                    let res = geocode_single_community(&svc, lead_id, force);
                    let mut group_ok = false;
                    let mut coords: Option<(f64, f64, String, String, String)> = None;
                    if let Ok(val) = res {
                        if val.get("ok").and_then(Value::as_bool).unwrap_or(false) {
                            group_ok = true;
                            if let Some(cval) = val.get("community") {
                                if let (Some(lat), Some(lng)) = (
                                    cval.get("latitude").and_then(Value::as_f64),
                                    cval.get("longitude").and_then(Value::as_f64),
                                ) {
                                    coords = Some((
                                        lat,
                                        lng,
                                        cval.get("geo_source")
                                            .and_then(Value::as_str)
                                            .unwrap_or("xingfuli")
                                            .to_string(),
                                        cval.get("geo_address")
                                            .and_then(Value::as_str)
                                            .unwrap_or("")
                                            .to_string(),
                                        cval.get("geo_bizcircle")
                                            .and_then(Value::as_str)
                                            .unwrap_or("")
                                            .to_string(),
                                    ));
                                }
                            }
                        }
                    }

                    if group_ok {
                        resolved_ids.insert(lead_id);
                        if let Some((lat, lng, ref src, ref addr, ref biz)) = coords {
                            for sibling in group.iter().skip(1) {
                                if let Some(sid) = sibling.id {
                                    let _ = svc.db.update_community_geo(
                                        sid,
                                        Some(lat),
                                        Some(lng),
                                        src,
                                        addr,
                                        biz,
                                    );
                                    resolved_ids.insert(sid);
                                }
                            }
                        }
                    }

                    let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
                    g.completed += group.len();
                    if group_ok {
                        g.succeeded += group.len();
                        g.updated_count = resolved_ids.len();
                    } else {
                        g.failed += group.len();
                    }
                }
                Ok(())
            })();

            let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
            g.running = false;
            g.finished_at = Some(now_iso());
            if let Err(e) = run_res {
                g.last_error = Some(e.to_string());
                g.current_item = format!("定位异常: {e}");
            } else {
                g.current_item = format!(
                    "定位完成（成功 {} / 共 {} 项）",
                    g.succeeded, g.total
                );
            }
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn wgs84_to_gcj02_shifts_china_coordinates_and_preserves_outside() {
        let (glng, glat) = wgs84_to_gcj02(119.2965, 26.0745);
        assert!(is_valid_china_coord(glat, glng));
        assert!((glng - 119.2965).abs() > 0.001 && (glng - 119.2965).abs() < 0.01);
        assert!((glat - 26.0745).abs() > 0.0005 && (glat - 26.0745).abs() < 0.01);

        let (olng, olat) = wgs84_to_gcj02(-74.006, 40.7128);
        assert_eq!((olng, olat), (-74.006, 40.7128));
    }

    #[test]
    fn haversine_distance_matches_fuzhou_gulou_to_gaoxinqu() {
        let km = haversine_km(26.082284, 119.29929, 26.049046, 119.214964);
        assert!(km > 8.5 && km < 10.0, "expected ~9.2 km, got {km}");
    }

    #[test]
    fn province_and_admin_matching_handles_suffixes() {
        assert_eq!(province_adcode("福建"), Some("350000"));
        assert_eq!(province_adcode("福建省"), Some("350000"));
        assert_eq!(province_adcode("内蒙古自治区"), Some("150000"));
        assert_eq!(direct_city_adcode("北京市"), Some("110000"));
        assert!(names_match_admin("福州市", "福州"));
        assert!(names_match_admin("仓山区", "仓山"));
        assert!(!names_match_admin("福州市", "厦门市"));
    }

    #[test]
    fn geojson_bbox_and_urban_center_extraction_works() {
        let gj = json!({
            "type": "FeatureCollection",
            "features": [
                {
                    "type": "Feature",
                    "properties": {"name": "闽侯县", "center": [119.145, 26.148]},
                    "geometry": {"type": "Polygon", "coordinates": [[[119.0, 26.0], [119.2, 26.0], [119.2, 26.2], [119.0, 26.2], [119.0, 26.0]]]}
                },
                {
                    "type": "Feature",
                    "properties": {"name": "鼓楼区", "center": [119.299, 26.082]},
                    "geometry": {"type": "Polygon", "coordinates": [[[119.25, 26.05], [119.35, 26.05], [119.35, 26.12], [119.25, 26.12], [119.25, 26.05]]]}
                }
            ]
        });
        let (bbox, center) = compute_geojson_bbox_and_center(&gj);
        assert_eq!(bbox, vec![119.0, 26.0, 119.35, 26.2]);
        assert_eq!(center, Some((119.299, 26.082)));
    }

    #[test]
    fn db_city_boundary_cache_and_sibling_geocode_reuse_work_offline() {
        use crate::config::AppPaths;
        use crate::db::Database;
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths {
            root_dir: dir.path().to_path_buf(),
            data_dir: dir.path().join("data"),
            db_path: dir.path().join("data").join("test.db"),
            log_dir: dir.path().join("logs"),
            frontend_dir: dir.path().join("frontend"),
            exe_path: dir.path().join("test.exe"),
        };
        let db = Database::open(&paths.db_path).unwrap();
        let gj = json!({"type": "FeatureCollection", "features": [{"type": "Feature", "properties": {"name": "鼓楼区"}, "geometry": {"type": "Polygon", "coordinates": []}}]});
        db.upsert_city_boundary("city:福州", "福州", "福建", "350100", "city", Some((119.306, 26.075)), &[119.0, 26.0, 119.6, 26.3], &gj).unwrap();
        let cached = db.get_city_boundary("city:福州").unwrap().unwrap();
        assert_eq!(cached["adcode"], "350100");
        assert_eq!(cached["center"], json!([119.306, 26.075]));

        let svc = HomeViewerService::from_db(db, paths);
        let comms = svc.ensure_default_watchlist().unwrap();
        assert!(comms.len() >= 2);
        let id1 = comms[0].id.unwrap();
        let id2 = comms[1].id.unwrap();
        svc.db.update_community_geo(id1, Some(26.049046), Some(119.214964), "xingfuli", "高新大道1号", "高新区").unwrap();

        // Sibling track #2 shares the exact same fang_newcode -> instant offline reuse!
        let res = geocode_single_community(&svc, id2, false).unwrap();
        assert_eq!(res["ok"], true);
        assert_eq!(res["cached"], true);
        assert_eq!(res["community"]["latitude"], 26.049046);
        assert_eq!(res["community"]["longitude"], 119.214964);
        assert_eq!(res["community"]["geo_address"], "高新大道1号");

        // Cached boundary resolves offline without hitting network
        let bnd = resolve_city_boundary(&svc, "福州").unwrap();
        assert_eq!(bnd["cached"], true);
        assert_eq!(bnd["adcode"], "350100");
    }

    #[test]
    fn map_tile_validation_disk_cache_hit_and_clear_work_offline() {
        use crate::config::AppPaths;
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths {
            root_dir: dir.path().to_path_buf(),
            data_dir: dir.path().join("data"),
            db_path: dir.path().join("data").join("test.db"),
            log_dir: dir.path().join("logs"),
            frontend_dir: dir.path().join("frontend"),
            exe_path: dir.path().join("test.exe"),
        };

        assert!(validate_tile_request("../etc", 12, 10, 10).is_err());
        assert!(validate_tile_request("street", 2, 0, 0).is_err());
        assert!(validate_tile_request("street", 19, 0, 0).is_err());
        assert!(validate_tile_request("street", 4, 16, 0).is_err());
        assert!(validate_tile_request("street", 12, 3404, 1745).is_ok());

        let mut fake_png = b"\x89PNG\r\n\x1a\n".to_vec();
        fake_png.extend_from_slice(&[0u8; 96]);
        assert!(is_valid_image_bytes("png", &fake_png));
        assert!(!is_valid_image_bytes("png", b"<html>blocked</html>"));

        let spec = validate_tile_request("street", 12, 3404, 1745).unwrap();
        let dest = tile_file_path(&tile_cache_dir(&paths), spec, 12, 3404, 1745);
        write_tile_atomic(&dest, &fake_png).unwrap();

        // Served directly from local disk cache without network
        let hit = fetch_or_cache_map_tile(&paths, "street", 12, 3404, 1745).unwrap();
        assert!(hit.cached);
        assert_eq!(hit.content_type, "image/png");
        assert_eq!(hit.bytes, fake_png);

        let stats = get_tile_cache_stats(&paths);
        assert_eq!(stats["tile_count"], 1);
        assert_eq!(stats["total_bytes"], fake_png.len() as u64);

        let cleared = clear_tile_cache(&paths).unwrap();
        assert_eq!(cleared["ok"], true);
        assert_eq!(cleared["cleared_tiles"], 1);
        assert_eq!(cleared["stats"]["tile_count"], 0);
    }
}
