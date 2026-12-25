use crate::models::{Community, DISCOVERY_SUFFIXES};
use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::sync::LazyLock;

pub(super) fn select_fang_candidate<'a>(
    found: &'a [Value],
    display_name: &str,
    match_keywords: &[String],
) -> Option<&'a Value> {
    let target = crate::analytics::norm_name(display_name);
    let exact = found.iter().find(|item| {
        item["name"].as_str().is_some_and(|name| crate::analytics::norm_name(name) == target)
    });
    // When a specific community was selected, a sibling's ID would supply the wrong price.
    if matches!(match_keywords, [name] if crate::analytics::norm_name(name) == target) {
        exact
    } else {
        exact.or_else(|| found.first())
    }
}

static RE_PARENS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\([^)]*\)|（[^）]*）").unwrap());

pub(crate) fn infer_search_keyword(name: &str) -> String {
    let cleaned = RE_PARENS.replace_all(name, "").trim().to_string();
    for suf in DISCOVERY_SUFFIXES {
        if let Some(stem) = cleaned.strip_suffix(suf) {
            if stem.chars().count() >= 2 {
                return stem.trim().to_string();
            }
        }
    }
    if cleaned.is_empty() {
        name.trim().to_string()
    } else {
        cleaned
    }
}

pub(crate) fn parse_opt_f64(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

pub(crate) fn parse_str_vec(v: Option<&Value>) -> Option<Vec<String>> {
    let arr = v?.as_array()?;
    Some(
        arr.iter()
            .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect(),
    )
}

pub(crate) fn parse_int_vec(v: Option<&Value>) -> Option<Vec<i32>> {
    let arr = v?.as_array()?;
    Some(
        arr.iter()
            .filter_map(|x| {
                x.as_i64()
                    .map(|n| n as i32)
                    .or_else(|| x.as_str().and_then(|s| s.trim().parse::<i32>().ok()))
            })
            .collect(),
    )
}

pub(crate) fn parse_batch_add_items(payload: &Value) -> Vec<BatchAddItem> {
    let Some(raw_items) = payload.get("items").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut items = Vec::with_capacity(raw_items.len());
    for it in raw_items {
        if let Ok(parsed) = serde_json::from_value::<BatchAddItem>(it.clone()) {
            items.push(parsed);
        } else if let Some(s) = it.as_str() {
            items.push(BatchAddItem {
                display_name: s.to_string(),
                district: String::new(),
                search_keyword: String::new(),
                fang_newcode: String::new(),
                property_segment: String::new(),
                notes: String::new(),
            });
        }
    }
    items
}

#[derive(Debug, Clone, Deserialize)]
pub struct BatchAddItem {
    pub display_name: String,
    #[serde(default)]
    pub district: String,
    #[serde(default)]
    pub search_keyword: String,
    #[serde(default)]
    pub fang_newcode: String,
    #[serde(default)]
    pub property_segment: String,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone)]
pub(crate) struct AddCommunityInput {
    pub(crate) city: String,
    pub(crate) display_name: String,
    pub(crate) district: String,
    pub(crate) search_keyword: String,
    pub(crate) fang_newcode: String,
    pub(crate) source_preference: String,
    pub(crate) match_keywords: Option<Vec<String>>,
    pub(crate) exclude_keywords: Option<Vec<String>>,
    pub(crate) property_segment: String,
    pub(crate) min_area: Option<f64>,
    pub(crate) max_area: Option<f64>,
    pub(crate) room_counts: Option<Vec<i32>>,
    pub(crate) title_include_keywords: Option<Vec<String>>,
    pub(crate) title_exclude_keywords: Option<Vec<String>>,
    pub(crate) dedup_similar: bool,
    pub(crate) sale_discount_pct: Option<f64>,
    pub(crate) vacancy_months: Option<f64>,
    pub(crate) annual_holding_cost_sqm: Option<f64>,
    pub(crate) tx_cost_pct: Option<f64>,
    pub(crate) notes: String,
    pub(crate) auto_discover: bool,
}

impl AddCommunityInput {
    pub(crate) fn from_json(payload: &Value) -> Self {
        Self {
            city: payload
                .get("city")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            display_name: payload
                .get("display_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            district: payload
                .get("district")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            search_keyword: payload
                .get("search_keyword")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            fang_newcode: payload
                .get("fang_newcode")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            source_preference: payload
                .get("source_preference")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            match_keywords: parse_str_vec(payload.get("match_keywords")),
            exclude_keywords: parse_str_vec(payload.get("exclude_keywords")),
            property_segment: payload
                .get("property_segment")
                .and_then(|v| v.as_str())
                .unwrap_or("all")
                .to_string(),
            min_area: parse_opt_f64(payload.get("min_area")),
            max_area: parse_opt_f64(payload.get("max_area")),
            room_counts: parse_int_vec(payload.get("room_counts")),
            title_include_keywords: parse_str_vec(payload.get("title_include_keywords")),
            title_exclude_keywords: parse_str_vec(payload.get("title_exclude_keywords")),
            dedup_similar: payload
                .get("dedup_similar")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            sale_discount_pct: parse_opt_f64(payload.get("sale_discount_pct")),
            vacancy_months: parse_opt_f64(payload.get("vacancy_months")),
            annual_holding_cost_sqm: parse_opt_f64(payload.get("annual_holding_cost_sqm")),
            tx_cost_pct: parse_opt_f64(payload.get("tx_cost_pct")),
            notes: payload
                .get("notes")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            auto_discover: payload
                .get("auto_discover")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct CommunityPatch {
    pub(crate) display_name: Option<String>,
    pub(crate) province: Option<String>,
    pub(crate) city: Option<String>,
    pub(crate) city_code: Option<String>,
    pub(crate) district: Option<String>,
    pub(crate) search_keyword: Option<String>,
    pub(crate) fang_newcode: Option<String>,
    pub(crate) source_preference: Option<String>,
    pub(crate) match_keywords: Option<Vec<String>>,
    pub(crate) exclude_keywords: Option<Vec<String>>,
    pub(crate) property_segment: Option<String>,
    pub(crate) min_area: Option<Option<f64>>,
    pub(crate) max_area: Option<Option<f64>>,
    pub(crate) room_counts: Option<Vec<i32>>,
    pub(crate) title_include_keywords: Option<Vec<String>>,
    pub(crate) title_exclude_keywords: Option<Vec<String>>,
    pub(crate) dedup_similar: Option<bool>,
    pub(crate) sale_discount_pct: Option<f64>,
    pub(crate) vacancy_months: Option<f64>,
    pub(crate) annual_holding_cost_sqm: Option<f64>,
    pub(crate) tx_cost_pct: Option<f64>,
    pub(crate) enabled: Option<bool>,
    pub(crate) notes: Option<String>,
    pub(crate) latitude: Option<Option<f64>>,
    pub(crate) longitude: Option<Option<f64>>,
    pub(crate) geo_source: Option<String>,
    pub(crate) geo_address: Option<String>,
    pub(crate) geo_bizcircle: Option<String>,
}

impl CommunityPatch {
    pub(crate) fn from_json(fields: &Map<String, Value>) -> Self {
        Self {
            display_name: fields
                .get("display_name")
                .and_then(Value::as_str)
                .map(str::to_owned),
            province: fields
                .get("province")
                .and_then(Value::as_str)
                .map(str::to_owned),
            city: fields.get("city").and_then(Value::as_str).map(str::to_owned),
            city_code: fields
                .get("city_code")
                .and_then(Value::as_str)
                .map(str::to_owned),
            district: fields
                .get("district")
                .and_then(Value::as_str)
                .map(str::to_owned),
            search_keyword: fields
                .get("search_keyword")
                .and_then(Value::as_str)
                .map(str::to_owned),
            fang_newcode: fields
                .get("fang_newcode")
                .and_then(Value::as_str)
                .map(str::to_owned),
            source_preference: fields
                .get("source_preference")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_owned()),
            match_keywords: fields
                .get("match_keywords")
                .map(|v| parse_str_vec(Some(v)).unwrap_or_default()),
            exclude_keywords: fields
                .get("exclude_keywords")
                .map(|v| parse_str_vec(Some(v)).unwrap_or_default()),
            property_segment: fields
                .get("property_segment")
                .and_then(Value::as_str)
                .map(str::to_owned),
            min_area: fields.get("min_area").map(|v| parse_opt_f64(Some(v))),
            max_area: fields.get("max_area").map(|v| parse_opt_f64(Some(v))),
            room_counts: fields
                .get("room_counts")
                .map(|v| parse_int_vec(Some(v)).unwrap_or_default()),
            title_include_keywords: fields
                .get("title_include_keywords")
                .map(|v| parse_str_vec(Some(v)).unwrap_or_default()),
            title_exclude_keywords: fields
                .get("title_exclude_keywords")
                .map(|v| parse_str_vec(Some(v)).unwrap_or_default()),
            dedup_similar: fields.get("dedup_similar").and_then(Value::as_bool),
            sale_discount_pct: parse_opt_f64(fields.get("sale_discount_pct")),
            vacancy_months: parse_opt_f64(fields.get("vacancy_months")),
            annual_holding_cost_sqm: parse_opt_f64(fields.get("annual_holding_cost_sqm")),
            tx_cost_pct: parse_opt_f64(fields.get("tx_cost_pct")),
            enabled: fields.get("enabled").and_then(Value::as_bool),
            notes: fields
                .get("notes")
                .and_then(Value::as_str)
                .map(str::to_owned),
            latitude: fields.get("latitude").map(|v| parse_opt_f64(Some(v))),
            longitude: fields.get("longitude").map(|v| parse_opt_f64(Some(v))),
            geo_source: fields
                .get("geo_source")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_owned()),
            geo_address: fields
                .get("geo_address")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_owned()),
            geo_bizcircle: fields
                .get("geo_bizcircle")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_owned()),
        }
    }

    pub(crate) fn apply_to(self, comm: &mut Community) {
        if let Some(v) = self.display_name {
            comm.display_name = v;
        }
        if let Some(v) = self.province {
            comm.province = v;
        }
        if let Some(v) = self.city {
            comm.city = v;
        }
        if let Some(v) = self.city_code {
            comm.city_code = v;
        }
        if let Some(v) = self.district {
            comm.district = v;
        }
        if let Some(v) = self.search_keyword {
            comm.search_keyword = v;
        }
        if let Some(v) = self.fang_newcode {
            comm.fang_newcode = v;
        }
        if let Some(v) = self.source_preference {
            comm.source_preference = v;
        }
        if let Some(v) = self.match_keywords {
            comm.match_keywords = v;
        }
        if let Some(v) = self.exclude_keywords {
            comm.exclude_keywords = v;
        }
        if let Some(v) = self.property_segment {
            comm.property_segment = v;
        }
        if let Some(v) = self.min_area {
            comm.min_area = v;
        }
        if let Some(v) = self.max_area {
            comm.max_area = v;
        }
        if let Some(v) = self.room_counts {
            comm.room_counts = v;
        }
        if let Some(v) = self.title_include_keywords {
            comm.title_include_keywords = v;
        }
        if let Some(v) = self.title_exclude_keywords {
            comm.title_exclude_keywords = v;
        }
        if let Some(v) = self.dedup_similar {
            comm.dedup_similar = v;
        }
        if let Some(v) = self.sale_discount_pct {
            comm.sale_discount_pct = v;
        }
        if let Some(v) = self.vacancy_months {
            comm.vacancy_months = v;
        }
        if let Some(v) = self.annual_holding_cost_sqm {
            comm.annual_holding_cost_sqm = v;
        }
        if let Some(v) = self.tx_cost_pct {
            comm.tx_cost_pct = v;
        }
        if let Some(v) = self.enabled {
            comm.enabled = v;
        }
        if let Some(v) = self.notes {
            comm.notes = v;
        }
        let mut geo_changed = false;
        if let Some(v) = self.latitude {
            comm.latitude = v;
            geo_changed = true;
        }
        if let Some(v) = self.longitude {
            comm.longitude = v;
            geo_changed = true;
        }
        if let Some(v) = self.geo_source {
            comm.geo_source = v;
            geo_changed = true;
        }
        if let Some(v) = self.geo_address {
            comm.geo_address = v;
            geo_changed = true;
        }
        if let Some(v) = self.geo_bizcircle {
            comm.geo_bizcircle = v;
            geo_changed = true;
        }
        if geo_changed {
            comm.geo_updated_at = crate::config::now_iso();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_selected_neighborhood_never_inherits_a_siblings_fang_code() {
        let hits = [
            json!({"name":"世欧王庄四区", "newcode":"four"}),
            json!({"name":"世欧王庄一区", "newcode":"one"}),
        ];
        let target = "世欧王庄一区";
        let terms = [target.to_string()];
        assert_eq!(select_fang_candidate(&hits, target, &terms).unwrap()["newcode"], "one");
        assert!(select_fang_candidate(&hits[..1], target, &terms).is_none());
        assert_eq!(select_fang_candidate(&hits, "世欧王庄", &[]), hits.first());
    }

    #[test]
    fn community_patch_preserves_partial_updates_and_explicit_null_clears() {
        let mut comm = Community {
            id: Some(1),
            display_name: "原名".into(),
            province: "福建".into(),
            city: "福州".into(),
            city_code: "fz".into(),
            district: "鼓楼".into(),
            search_keyword: "旧词".into(),
            fang_newcode: "123".into(),
            source_preference: "beike".into(),
            match_keywords: vec!["原匹配".into()],
            exclude_keywords: vec!["原排除".into()],
            property_segment: "residential".into(),
            min_area: Some(60.0),
            max_area: Some(120.0),
            room_counts: vec![2, 3],
            title_include_keywords: vec!["含".into()],
            title_exclude_keywords: vec!["不含".into()],
            dedup_similar: true,
            sale_discount_pct: 5.0,
            vacancy_months: 0.5,
            annual_holding_cost_sqm: 12.0,
            tx_cost_pct: 3.0,
            enabled: true,
            notes: "旧备注".into(),
            latitude: None,
            longitude: None,
            geo_source: String::new(),
            geo_address: String::new(),
            geo_bizcircle: String::new(),
            geo_updated_at: String::new(),
            created_at: "2026-01-01".into(),
            updated_at: "2026-01-01".into(),
        };

        let patch_val = json!({
            "display_name": "新名",
            "source_preference": "  xingfuli  ",
            "match_keywords": ["新1", "  ", "新2"],
            "min_area": null,
            "max_area": "135.5",
            "room_counts": [1, "4"],
            "sale_discount_pct": "7.5",
            "vacancy_months": null,
            "enabled": false,
        });
        let patch = CommunityPatch::from_json(patch_val.as_object().unwrap());
        patch.apply_to(&mut comm);

        assert_eq!(comm.display_name, "新名");
        assert_eq!(comm.province, "福建");
        assert_eq!(comm.source_preference, "xingfuli");
        assert_eq!(comm.match_keywords, vec!["新1", "新2"]);
        assert_eq!(comm.exclude_keywords, vec!["原排除"]);
        assert_eq!(comm.min_area, None);
        assert_eq!(comm.max_area, Some(135.5));
        assert_eq!(comm.room_counts, vec![1, 4]);
        assert_eq!(comm.sale_discount_pct, 7.5);
        assert_eq!(comm.vacancy_months, 0.5);
        assert!(!comm.enabled);
        assert_eq!(comm.notes, "旧备注");
    }
}
