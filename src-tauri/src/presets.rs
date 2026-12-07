use crate::service::{AddCommunityInput, HomeViewerService};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;

const FUZHOU_CORE_50_JSON: &str = include_str!("../data/fuzhou_core_50.json");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PresetItem {
    pub district: String,
    pub display_name: String,
    pub search_keyword: String,
    pub fang_newcode: String,
    #[serde(default)]
    pub match_keywords: Vec<String>,
    #[serde(default = "default_res")]
    pub property_segment: String,
    #[serde(default)]
    pub notes: String,
}

fn default_res() -> String {
    "residential".to_string()
}

pub fn load_fuzhou_core_50() -> Vec<PresetItem> {
    serde_json::from_str(FUZHOU_CORE_50_JSON).expect("embedded fuzhou_core_50.json must be valid")
}

pub fn install_fuzhou_core_preset(service: &HomeViewerService) -> Result<Value> {
    service.ensure_default_watchlist()?;
    let existing = service.db.list_communities(false)?;
    let existing_names: HashSet<String> = existing.iter().map(|c| c.display_name.clone()).collect();
    let existing_codes: HashSet<(String, String)> = existing
        .iter()
        .filter(|c| !c.fang_newcode.is_empty())
        .map(|c| (c.fang_newcode.clone(), c.property_segment.clone()))
        .collect();

    let mut added: Vec<String> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();

    for spec in load_fuzhou_core_50() {
        let code_key = (spec.fang_newcode.clone(), spec.property_segment.clone());
        if existing_names.contains(&spec.display_name) || existing_codes.contains(&code_key) {
            skipped.push(spec.display_name);
            continue;
        }
        service.add_community(AddCommunityInput {
            city: "福州".to_string(),
            display_name: spec.display_name.clone(),
            district: spec.district,
            search_keyword: spec.search_keyword,
            fang_newcode: spec.fang_newcode,
            source_preference: String::new(),
            match_keywords: Some(spec.match_keywords),
            exclude_keywords: None,
            property_segment: spec.property_segment,
            min_area: None,
            max_area: None,
            room_counts: None,
            title_include_keywords: None,
            title_exclude_keywords: None,
            dedup_similar: true,
            sale_discount_pct: None,
            vacancy_months: None,
            annual_holding_cost_sqm: None,
            tx_cost_pct: None,
            notes: spec.notes,
            auto_discover: false,
            sync_now: false,
        })?;
        added.push(spec.display_name);
    }

    let total_watchlist = service.db.list_communities(false)?.len();
    Ok(json!({
        "preset": "fuzhou-core",
        "added_count": added.len(),
        "skipped_count": skipped.len(),
        "total_watchlist": total_watchlist,
        "added": added,
        "skipped": skipped,
    }))
}
