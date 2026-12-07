use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const CITIES_JSON: &str = include_str!("../data/cities.json");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CityInfo {
    pub name: String,
    pub province: String,
    pub fang_code: String,
    pub lianjia_code: Option<String>,
    pub lianjia_city_id: Option<i64>,
    #[serde(default)]
    pub fc917_code: Option<String>,
    #[serde(default)]
    pub code_5i5j: Option<String>,
    #[serde(default)]
    pub anjuke_code: Option<String>,
}

impl CityInfo {
    pub fn effective_anjuke_code(&self) -> &str {
        self.anjuke_code
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.fang_code)
    }

    pub fn supports_source(&self, source_id: &str) -> bool {
        match source_id {
            "fang" => !self.fang_code.is_empty(),
            "xingfuli" => !self.fang_code.is_empty(),
            "917fc" => self.fc917_code.as_deref().map(|s| !s.is_empty()).unwrap_or(false),
            "5i5j" => self.code_5i5j.as_deref().map(|s| !s.is_empty()).unwrap_or(false),
            "beike" => self.lianjia_code.as_deref().map(|s| !s.is_empty()).unwrap_or(false),
            "anjuke" => !self.effective_anjuke_code().is_empty(),
            "wuba" => !self.fang_code.is_empty(),
            _ => false,
        }
    }

    pub fn supported_sources(&self) -> Vec<&'static str> {
        let mut out = Vec::with_capacity(7);
        for id in ["fang", "xingfuli", "917fc", "5i5j", "beike", "anjuke", "wuba"] {
            if self.supports_source(id) {
                out.push(id);
            }
        }
        out
    }
}

#[derive(Debug, Deserialize)]
struct RawCity {
    #[serde(default)]
    province: String,
    fang_code: String,
    lianjia_code: Option<String>,
    lianjia_city_id: Option<i64>,
    #[serde(default)]
    fc917_code: Option<String>,
    #[serde(default)]
    code_5i5j: Option<String>,
    #[serde(default)]
    anjuke_code: Option<String>,
}

static CITY_REGISTRY: Lazy<HashMap<String, CityInfo>> = Lazy::new(|| {
    let raw: HashMap<String, RawCity> =
        serde_json::from_str(CITIES_JSON).expect("embedded cities.json must be valid");
    raw.into_iter()
        .map(|(name, info)| {
            let ci = CityInfo {
                name: name.clone(),
                province: info.province,
                fang_code: info.fang_code,
                lianjia_code: info.lianjia_code,
                lianjia_city_id: info.lianjia_city_id,
                fc917_code: info.fc917_code,
                code_5i5j: info.code_5i5j,
                anjuke_code: info.anjuke_code,
            };
            (name, ci)
        })
        .collect()
});

pub fn count_cities_for_source(source_id: &str) -> usize {
    CITY_REGISTRY
        .values()
        .filter(|c| c.supports_source(source_id))
        .count()
}

static RE_PROV_PREFIX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^[\p{Han}]{2,6}?(?:省|自治区)").unwrap());
static RE_CITY_SUFFIX: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?:市|地区|自治州)$").unwrap());

pub fn normalize_city_query(raw: &str) -> String {
    let s = raw.trim();
    let s = RE_PROV_PREFIX.replace(s, "");
    let s = RE_CITY_SUFFIX.replace(&s, "");
    s.trim().to_string()
}

pub fn resolve_city(query: &str) -> Option<CityInfo> {
    let raw = query.trim();
    if raw.is_empty() {
        return None;
    }
    let reg = &*CITY_REGISTRY;

    if let Some(c) = reg.get(raw) {
        return Some(c.clone());
    }
    let norm = normalize_city_query(raw);
    if let Some(c) = reg.get(&norm) {
        return Some(c.clone());
    }

    let low = raw.to_lowercase();
    for info in reg.values() {
        if info.fang_code == low {
            return Some(info.clone());
        }
    }

    let mut keys: Vec<&String> = reg.keys().collect();
    keys.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()));
    for name in keys {
        if name.chars().count() >= 2 && raw.contains(name.as_str()) {
            return reg.get(name).cloned();
        }
    }
    None
}

pub fn list_cities(query: &str, limit: usize) -> Vec<CityInfo> {
    let reg = &*CITY_REGISTRY;
    let q = query.trim().to_lowercase();
    let q_norm = normalize_city_query(query).to_lowercase();

    let mut items: Vec<CityInfo> = reg
        .values()
        .filter(|c| {
            if q.is_empty() {
                return true;
            }
            c.name.to_lowercase().contains(&q)
                || (!q_norm.is_empty() && c.name.to_lowercase().contains(&q_norm))
                || c.province.to_lowercase().contains(&q)
                || c.fang_code.to_lowercase() == q
        })
        .cloned()
        .collect();

    const PRIORITY: &[&str] = &[
        "福州", "厦门", "泉州", "北京", "上海", "广州", "深圳", "杭州", "南京", "苏州", "成都",
        "重庆", "武汉", "西安", "长沙", "青岛", "合肥", "郑州", "天津", "宁波",
    ];
    let prio_of = |name: &str| -> usize {
        PRIORITY
            .iter()
            .position(|&p| p == name)
            .unwrap_or(999)
    };

    items.sort_by(|a, b| {
        prio_of(&a.name)
            .cmp(&prio_of(&b.name))
            .then_with(|| a.province.cmp(&b.province))
            .then_with(|| a.name.cmp(&b.name))
    });
    items.truncate(limit);
    items
}
