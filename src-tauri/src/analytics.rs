mod insights;

pub use insights::{
    compute_asset_assessment, compute_community_dynamics, compute_leverage_metrics,
    compute_room_breakdown, AssetQualityProfile, BargainOpportunity, CommunityDynamics,
    CompositeAssetScore, LeverageMetrics, LeverageParams, LiquidityMetrics, ListingDynamicMeta,
    PriceCutEvent, PropertyRightsKind, RoomCohortRow, SampleConfidence, YieldDriver,
};

use crate::models::{
    canonical_source_id, source_display_name, BenchmarkInfo, Community, DailySnapshot,
    LianjiaSupplyInfo, ListingRecord,
};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

const MIN_AREA_SQM: f64 = 8.0;
const MAX_AREA_SQM: f64 = 2000.0;
const MIN_SALE_UNIT_SQM: f64 = 1500.0;
const MAX_SALE_UNIT_SQM: f64 = 400_000.0;
const MIN_RENT_MONTHLY: f64 = 200.0;
const MAX_RENT_MONTHLY: f64 = 200_000.0;
const MIN_RENT_UNIT_SQM: f64 = 4.0;
const MAX_RENT_UNIT_SQM: f64 = 600.0;

static RE_ROOMS_NUM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d+)\s*(?:室|房|居)").unwrap());
static RE_ROOMS_CN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([一两二三四五六])\s*(?:室|房|居)").unwrap());

pub(crate) fn round_digits(val: f64, digits: i32) -> f64 {
    if !val.is_finite() {
        return val;
    }
    let prec = digits.max(0) as usize;
    let rounded = format!("{val:.prec$}").parse::<f64>().unwrap_or(val);
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

fn percentile(sorted_vals: &[f64], p: f64) -> f64 {
    let n = sorted_vals.len();
    if n == 0 {
        return 0.0;
    }
    if n == 1 {
        return sorted_vals[0];
    }
    let k = (n - 1) as f64 * p;
    let lo = k.floor() as usize;
    let hi = (lo + 1).min(n - 1);
    let frac = k - lo as f64;
    sorted_vals[lo] + (sorted_vals[hi] - sorted_vals[lo]) * frac
}

fn median_sorted(sorted_vals: &[f64]) -> Option<f64> {
    let n = sorted_vals.len();
    if n == 0 {
        return None;
    }
    if n % 2 == 1 {
        Some(sorted_vals[n / 2])
    } else {
        Some((sorted_vals[n / 2 - 1] + sorted_vals[n / 2]) / 2.0)
    }
}

pub(crate) fn median_of(vals: &[f64]) -> Option<f64> {
    if vals.is_empty() {
        return None;
    }
    let mut s = vals.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    median_sorted(&s)
}

pub(crate) fn mean_of(vals: &[f64]) -> Option<f64> {
    if vals.is_empty() {
        return None;
    }
    Some(vals.iter().sum::<f64>() / vals.len() as f64)
}

pub(crate) fn norm_name(s: &str) -> String {
    s.replace(['·', '•', ' '], "").to_lowercase()
}

pub(crate) fn extract_bedroom_count(rooms: &str, title: &str) -> Option<i32> {
    for src in [rooms, title] {
        if let Some(caps) = RE_ROOMS_NUM.captures(src) {
            if let Ok(n) = caps[1].parse::<i32>() {
                return Some(n);
            }
        }
    }
    let combined = format!("{rooms} {title}");
    if let Some(caps) = RE_ROOMS_CN.captures(&combined) {
        return match &caps[1] {
            "一" => Some(1),
            "两" | "二" => Some(2),
            "三" => Some(3),
            "四" => Some(4),
            "五" => Some(5),
            "六" => Some(6),
            _ => None,
        };
    }
    None
}

pub fn matches_community(rec: &ListingRecord, community: &Community) -> bool {
    let mut match_terms: Vec<String> = community
        .match_keywords
        .iter()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    if match_terms.is_empty() {
        match_terms.push(community.search_keyword.trim().to_string());
    }

    let exclude_terms: Vec<String> = community
        .exclude_keywords
        .iter()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();

    let label_norm = norm_name(&rec.community_label);
    let title_norm = norm_name(&rec.title);

    for ex in &exclude_terms {
        let ex_n = norm_name(ex);
        if !ex_n.is_empty()
            && (label_norm.contains(&ex_n) || (label_norm.is_empty() && title_norm.contains(&ex_n)))
        {
            return false;
        }
    }

    if !label_norm.is_empty() {
        return match_terms.iter().any(|mt| {
            let m = norm_name(mt);
            !m.is_empty() && label_norm.contains(&m)
        });
    }

    if ["附近", "旁边", "对面", "紧邻"]
        .iter()
        .any(|k| title_norm.contains(k))
    {
        return false;
    }

    match_terms.iter().any(|mt| {
        let m = norm_name(mt);
        !m.is_empty() && title_norm.contains(&m)
    })
}

fn dedup_signature(rec: &ListingRecord, listing_type: &str) -> (String, String, String, String) {
    let comm_k = norm_name(&rec.community_label);
    let rooms_k = norm_name(&rec.rooms);
    if listing_type == "sale" {
        let area_k = format!("{:.1}", rec.area_sqm.unwrap_or(0.0));
        let price_k = format!("{:.1}", rec.total_price_wan.unwrap_or(0.0));
        (comm_k, area_k, price_k, rooms_k)
    } else {
        let area_k = format!("{:.0}", rec.area_sqm.unwrap_or(0.0));
        let rent_k = format!("{:.0}", rec.monthly_rent.unwrap_or(0.0));
        (comm_k, area_k, rent_k, rooms_k)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct NetYieldMetrics {
    pub effective_sale_unit: Option<f64>,
    pub effective_net_rent_annual: Option<f64>,
    pub net_annual_yield_pct: Option<f64>,
    pub net_payback_years: Option<f64>,
}

pub fn compute_net_yield(
    sale_unit: Option<f64>,
    rent_unit: Option<f64>,
    sale_discount_pct: f64,
    vacancy_months: f64,
    annual_holding_cost_sqm: f64,
    tx_cost_pct: f64,
) -> NetYieldMetrics {
    let (Some(su), Some(ru)) = (sale_unit, rent_unit) else {
        return NetYieldMetrics::default();
    };
    if su <= 0.0 || ru <= 0.0 {
        return NetYieldMetrics::default();
    }

    let disc = sale_discount_pct.clamp(0.0, 50.0);
    let vac = vacancy_months.clamp(0.0, 11.5);
    let hold = annual_holding_cost_sqm.max(0.0);
    let tx = tx_cost_pct.clamp(0.0, 50.0);

    let eff_sale = round_digits(su * (1.0 - disc / 100.0) * (1.0 + tx / 100.0), 1);
    let eff_rent = round_digits((ru * (12.0 - vac) - hold).max(0.0), 2);
    if eff_sale <= 0.0 {
        return NetYieldMetrics {
            effective_sale_unit: None,
            effective_net_rent_annual: Some(eff_rent),
            net_annual_yield_pct: None,
            net_payback_years: None,
        };
    }
    let net_yield = round_digits((eff_rent / eff_sale) * 100.0, 3);
    let net_payback = if net_yield > 0.0 {
        Some(round_digits(100.0 / net_yield, 2))
    } else {
        None
    };

    NetYieldMetrics {
        effective_sale_unit: Some(eff_sale),
        effective_net_rent_annual: Some(eff_rent),
        net_annual_yield_pct: Some(net_yield),
        net_payback_years: net_payback,
    }
}

fn deduplicate_near_duplicates(
    listings: &mut [ListingRecord],
    mut ordered: Vec<usize>,
    listing_type: &str,
    deduped_count: &mut i64,
) -> Vec<usize> {
    ordered.sort_by_key(|&i| {
        let t = &listings[i].title;
        if t.contains("直卖") || t.contains("直租") {
            0
        } else {
            1
        }
    });
    let mut seen = HashSet::new();
    let mut kept = Vec::new();
    for idx in ordered {
        let sig = dedup_signature(&listings[idx], listing_type);
        if seen.contains(&sig) {
            listings[idx].excluded_reason = "duplicate_listing".to_string();
            *deduped_count += 1;
        } else {
            seen.insert(sig);
            kept.push(idx);
        }
    }
    kept
}

fn deduplicate_cross_source_listings(
    listings: &mut [ListingRecord],
    pass1_kept: Vec<usize>,
    listing_type: &str,
    deduped_count: &mut i64,
) -> Vec<usize> {
    let distinct_sources: HashSet<&'static str> = pass1_kept
        .iter()
        .map(|&i| canonical_source_id(&listings[i].source))
        .collect();
    if distinct_sources.len() <= 1 {
        return pass1_kept;
    }

    let mut seen_cross: HashMap<(String, String, String), &'static str> = HashMap::new();
    let mut kept = Vec::with_capacity(pass1_kept.len());
    for idx in pass1_kept {
        let rec = &listings[idx];
        let cur_src = canonical_source_id(&rec.source);
        let beds_k = extract_bedroom_count(&rec.rooms, &rec.title)
            .map(|b| format!("{b}室"))
            .unwrap_or_else(|| norm_name(&rec.rooms));
        let cross_key = if listing_type == "sale" {
            (
                format!("{:.0}", rec.area_sqm.unwrap_or(0.0)),
                format!("{:.1}", rec.total_price_wan.unwrap_or(0.0)),
                beds_k,
            )
        } else {
            (
                format!("{:.0}", rec.area_sqm.unwrap_or(0.0)),
                format!("{:.0}", rec.monthly_rent.unwrap_or(0.0)),
                beds_k,
            )
        };
        if let Some(&prev_src) = seen_cross.get(&cross_key) {
            if prev_src != cur_src {
                listings[idx].excluded_reason = "duplicate_listing".to_string();
                *deduped_count += 1;
                continue;
            }
        } else {
            seen_cross.insert(cross_key, cur_src);
        }
        kept.push(idx);
    }
    kept
}

fn flag_iqr_outliers(
    listings: &mut [ListingRecord],
    candidate_indices: &[usize],
    listing_type: &str,
) {
    if candidate_indices.len() < 6 {
        return;
    }
    let mut metric_vals: Vec<f64> = candidate_indices
        .iter()
        .filter_map(|&i| {
            if listing_type == "sale" {
                listings[i].unit_price_sqm
            } else {
                listings[i].rent_per_sqm_month
            }
        })
        .collect();
    metric_vals.sort_by(|a, b| a.total_cmp(b));
    let q1 = percentile(&metric_vals, 0.25);
    let q3 = percentile(&metric_vals, 0.75);
    let iqr = q3 - q1;
    let med = median_sorted(&metric_vals).unwrap_or(0.0);
    let margin = (iqr * 1.5).max(med * 0.25);
    let lo_fence = q1 - margin;
    let hi_fence = q3 + margin;

    for &idx in candidate_indices {
        let val = if listing_type == "sale" {
            listings[idx].unit_price_sqm
        } else {
            listings[idx].rent_per_sqm_month
        };
        if let Some(v) = val {
            if v < lo_fence || v > hi_fence {
                listings[idx].is_outlier = true;
            }
        }
    }
}

pub fn filter_and_flag_listings(
    mut listings: Vec<ListingRecord>,
    community: &Community,
    listing_type: &str,
) -> (Vec<ListingRecord>, Vec<ListingRecord>, i64) {
    let room_filter: HashSet<i32> = community.room_counts.iter().copied().collect();
    let inc_kw: Vec<String> = community
        .title_include_keywords
        .iter()
        .map(|k| norm_name(k))
        .filter(|k| !k.is_empty())
        .collect();
    let exc_kw: Vec<String> = community
        .title_exclude_keywords
        .iter()
        .map(|k| norm_name(k))
        .filter(|k| !k.is_empty())
        .collect();

    let mut eligible_indices: Vec<usize> = Vec::new();

    for (idx, rec) in listings.iter_mut().enumerate() {
        rec.is_outlier = false;
        if !rec.excluded_reason.is_empty() {
            continue;
        }
        if !matches_community(rec, community) {
            rec.excluded_reason = "community_mismatch".to_string();
            continue;
        }
        let Some(area) = rec.area_sqm else {
            rec.excluded_reason = "invalid_area".to_string();
            continue;
        };
        if !(MIN_AREA_SQM..=MAX_AREA_SQM).contains(&area) {
            rec.excluded_reason = "invalid_area".to_string();
            continue;
        }
        if let Some(min_a) = community.min_area {
            if area < min_a {
                rec.excluded_reason = "area_below_range".to_string();
                continue;
            }
        }
        if let Some(max_a) = community.max_area {
            if area > max_a {
                rec.excluded_reason = "area_above_range".to_string();
                continue;
            }
        }
        if !room_filter.is_empty() {
            match extract_bedroom_count(&rec.rooms, &rec.title) {
                Some(beds) if room_filter.contains(&beds) => {}
                _ => {
                    rec.excluded_reason = "room_mismatch".to_string();
                    continue;
                }
            }
        }

        let searchable = norm_name(&format!("{} {}", rec.title, rec.rooms));
        if !exc_kw.is_empty() && exc_kw.iter().any(|k| searchable.contains(k)) {
            rec.excluded_reason = "title_excluded".to_string();
            continue;
        }
        if !inc_kw.is_empty() && !inc_kw.iter().any(|k| searchable.contains(k)) {
            rec.excluded_reason = "title_not_matched".to_string();
            continue;
        }

        if listing_type == "sale" {
            match rec.unit_price_sqm {
                Some(up) if (MIN_SALE_UNIT_SQM..=MAX_SALE_UNIT_SQM).contains(&up) => {}
                _ => {
                    rec.excluded_reason = "invalid_price".to_string();
                    continue;
                }
            }
        } else {
            let valid_rent = match (rec.monthly_rent, rec.rent_per_sqm_month) {
                (Some(mr), Some(ru)) => {
                    (MIN_RENT_MONTHLY..=MAX_RENT_MONTHLY).contains(&mr)
                        && (MIN_RENT_UNIT_SQM..=MAX_RENT_UNIT_SQM).contains(&ru)
                }
                _ => false,
            };
            if !valid_rent {
                rec.excluded_reason = "invalid_rent".to_string();
                continue;
            }
        }

        eligible_indices.push(idx);
    }

    let mut deduped_count: i64 = 0;
    let candidate_indices: Vec<usize> = if community.dedup_similar && eligible_indices.len() > 1 {
        let pass1_kept = deduplicate_near_duplicates(
            &mut listings,
            eligible_indices,
            listing_type,
            &mut deduped_count,
        );
        deduplicate_cross_source_listings(
            &mut listings,
            pass1_kept,
            listing_type,
            &mut deduped_count,
        )
    } else {
        eligible_indices
    };

    flag_iqr_outliers(&mut listings, &candidate_indices, listing_type);

    let mut clean: Vec<ListingRecord> = candidate_indices
        .iter()
        .filter(|&&i| !listings[i].is_outlier)
        .map(|&i| listings[i].clone())
        .collect();

    if clean.is_empty() && !candidate_indices.is_empty() {
        for &idx in &candidate_indices {
            listings[idx].is_outlier = false;
        }
        clean = candidate_indices
            .iter()
            .map(|&i| listings[i].clone())
            .collect();
    }

    (listings, clean, deduped_count)
}

fn count_excluded(records: &[ListingRecord]) -> HashMap<String, i64> {
    let mut counts = HashMap::new();
    for r in records {
        if !r.excluded_reason.is_empty() {
            *counts.entry(r.excluded_reason.clone()).or_insert(0) += 1;
        }
    }
    counts
}

#[derive(Default)]
pub struct SnapshotContext<'a> {
    pub benchmark: Option<&'a BenchmarkInfo>,
    pub lianjia_benchmark: Option<&'a LianjiaSupplyInfo>,
    pub extra_meta: Option<Map<String, Value>>,
}

pub fn compute_daily_snapshot(
    community: &Community,
    snapshot_date: &str,
    fetched_at: &str,
    sale_listings: Vec<ListingRecord>,
    rent_listings: Vec<ListingRecord>,
    context: SnapshotContext<'_>,
) -> (DailySnapshot, Vec<ListingRecord>) {
    let SnapshotContext {
        benchmark,
        lianjia_benchmark: lianjia,
        extra_meta,
    } = context;
    let sale_raw = sale_listings.len() as i64;
    let rent_raw = rent_listings.len() as i64;

    let (annotated_sale, clean_sale, sale_deduped) =
        filter_and_flag_listings(sale_listings, community, "sale");
    let (annotated_rent, clean_rent, rent_deduped) =
        filter_and_flag_listings(rent_listings, community, "rent");

    let mut snap = DailySnapshot::new_empty(
        community.id.unwrap_or(0),
        snapshot_date.to_string(),
        fetched_at.to_string(),
    );
    snap.sale_count_raw = sale_raw;
    snap.sale_count_valid = clean_sale.len() as i64;
    snap.sale_count_deduped = sale_deduped;
    snap.rent_count_raw = rent_raw;
    snap.rent_count_valid = clean_rent.len() as i64;
    snap.rent_count_deduped = rent_deduped;

    if !clean_sale.is_empty() {
        let mut sale_units: Vec<f64> = clean_sale.iter().filter_map(|r| r.unit_price_sqm).collect();
        sale_units.sort_by(|a, b| a.total_cmp(b));
        let mut sale_totals: Vec<f64> = clean_sale.iter().filter_map(|r| r.total_price_wan).collect();
        sale_totals.sort_by(|a, b| a.total_cmp(b));
        let mut sale_areas: Vec<f64> = clean_sale.iter().filter_map(|r| r.area_sqm).collect();
        sale_areas.sort_by(|a, b| a.total_cmp(b));

        if let Some(m) = median_sorted(&sale_units) {
            snap.sale_unit_median = Some(round_digits(m, 1));
        }
        if let Some(avg) = mean_of(&sale_units) {
            snap.sale_unit_mean_trimmed = Some(round_digits(avg, 1));
        }
        if !sale_units.is_empty() {
            snap.sale_unit_p25 = Some(round_digits(percentile(&sale_units, 0.25), 1));
            snap.sale_unit_p75 = Some(round_digits(percentile(&sale_units, 0.75), 1));
        }
        if let Some(m) = median_sorted(&sale_totals) {
            snap.sale_total_median_wan = Some(round_digits(m, 2));
        }
        if let Some(m) = median_sorted(&sale_areas) {
            snap.sale_area_median = Some(round_digits(m, 2));
        }
    }

    if !clean_rent.is_empty() {
        let mut rent_units: Vec<f64> = clean_rent.iter().filter_map(|r| r.rent_per_sqm_month).collect();
        rent_units.sort_by(|a, b| a.total_cmp(b));
        let mut rent_months: Vec<f64> = clean_rent.iter().filter_map(|r| r.monthly_rent).collect();
        rent_months.sort_by(|a, b| a.total_cmp(b));
        let mut rent_areas: Vec<f64> = clean_rent.iter().filter_map(|r| r.area_sqm).collect();
        rent_areas.sort_by(|a, b| a.total_cmp(b));

        if let Some(m) = median_sorted(&rent_units) {
            snap.rent_unit_median = Some(round_digits(m, 2));
        }
        if let Some(avg) = mean_of(&rent_units) {
            snap.rent_unit_mean_trimmed = Some(round_digits(avg, 2));
        }
        if !rent_units.is_empty() {
            snap.rent_unit_p25 = Some(round_digits(percentile(&rent_units, 0.25), 2));
            snap.rent_unit_p75 = Some(round_digits(percentile(&rent_units, 0.75), 2));
        }
        if let Some(m) = median_sorted(&rent_months) {
            snap.rent_monthly_median = Some(round_digits(m, 1));
        }
        if let Some(m) = median_sorted(&rent_areas) {
            snap.rent_area_median = Some(round_digits(m, 2));
        }
    }

    if let Some(bm) = benchmark {
        snap.fang_benchmark_price = bm.benchmark_price_sqm.or(bm.weekly_price_sqm);
        snap.fang_benchmark_mom_pct = bm.benchmark_mom_pct;
        snap.fang_bizcircle_price = bm.bizcircle_price_sqm;
    }

    if let Some(lj) = lianjia {
        snap.lj_sale_count = lj.sale_count;
        snap.lj_rent_count = lj.rent_count;
        snap.lj_deal_count = lj.deal_count;
    }

    let mut yield_basis = "none";
    let mut effective_sale_basis = snap.sale_unit_median;
    if effective_sale_basis.is_some() && snap.rent_unit_median.is_some() {
        yield_basis = "listing_median";
    } else if effective_sale_basis.is_none()
        && snap.fang_benchmark_price.is_some()
        && snap.rent_unit_median.is_some()
        && matches!(community.property_segment.as_str(), "all" | "residential")
        && community.room_counts.is_empty()
    {
        effective_sale_basis = snap.fang_benchmark_price;
        yield_basis = "benchmark_fallback";
    }

    if let (Some(sb), Some(rm)) = (effective_sale_basis, snap.rent_unit_median) {
        if sb > 0.0 && rm > 0.0 {
            let ratio_monthly = rm / sb;
            snap.rent_to_sale_ratio_monthly = Some(round_digits(ratio_monthly, 6));
            snap.annual_yield_pct = Some(round_digits(ratio_monthly * 12.0 * 100.0, 3));
            let p2mr = round_digits(sb / rm, 1);
            snap.price_to_monthly_rent = Some(p2mr);
            snap.payback_years = Some(round_digits(p2mr / 12.0, 2));

            let net = compute_net_yield(
                Some(sb),
                Some(rm),
                community.sale_discount_pct,
                community.vacancy_months,
                community.annual_holding_cost_sqm,
                community.tx_cost_pct,
            );
            snap.effective_sale_unit = net.effective_sale_unit;
            snap.effective_net_rent_annual = net.effective_net_rent_annual;
            snap.net_annual_yield_pct = net.net_annual_yield_pct;
            snap.net_payback_years = net.net_payback_years;
        }
    }

    if let (Some(st), Some(rt)) = (snap.sale_unit_mean_trimmed, snap.rent_unit_mean_trimmed) {
        if st > 0.0 && rt > 0.0 {
            snap.annual_yield_trimmed_pct = Some(round_digits((rt * 12.0 / st) * 100.0, 3));
        }
    }

    if snap.annual_yield_pct.is_some() && snap.sale_count_valid > 0 && snap.rent_count_valid > 0 {
        snap.status = "ok".to_string();
    } else if snap.sale_count_valid > 0 || snap.rent_count_valid > 0 || snap.fang_benchmark_price.is_some() {
        snap.status = "partial".to_string();
        let mut missing = Vec::new();
        if snap.sale_count_valid == 0 {
            missing.push("有效二手房样本不足");
        }
        if snap.rent_count_valid == 0 {
            missing.push("有效整租样本不足");
        }
        snap.error_message = missing.join("；");
    } else {
        snap.status = "failed".to_string();
        snap.error_message = "未采集到有效售房或租房数据".to_string();
    }

    let mut meta = Map::new();
    meta.insert("yield_basis".into(), json!(yield_basis));
    meta.insert("dedup_similar".into(), json!(community.dedup_similar));
    meta.insert("sale_deduped".into(), json!(sale_deduped));
    meta.insert("rent_deduped".into(), json!(rent_deduped));
    meta.insert(
        "sale_outliers_flagged".into(),
        json!(annotated_sale.iter().filter(|r| r.is_outlier).count()),
    );
    meta.insert(
        "rent_outliers_flagged".into(),
        json!(annotated_rent.iter().filter(|r| r.is_outlier).count()),
    );
    meta.insert("sale_excluded_counts".into(), json!(count_excluded(&annotated_sale)));
    meta.insert("rent_excluded_counts".into(), json!(count_excluded(&annotated_rent)));
    meta.insert(
        "net_cost_params".into(),
        json!({
            "sale_discount_pct": community.sale_discount_pct,
            "vacancy_months": community.vacancy_months,
            "annual_holding_cost_sqm": community.annual_holding_cost_sqm,
            "tx_cost_pct": community.tx_cost_pct,
        }),
    );
    if let Some(bm) = benchmark {
        if let Ok(v) = serde_json::to_value(bm) {
            meta.insert("benchmark".into(), v);
        }
    }
    if let Some(lj) = lianjia {
        if let Ok(v) = serde_json::to_value(lj) {
            meta.insert("lianjia".into(), v);
        }
    }
    if let Some(extra) = extra_meta {
        for (k, v) in extra {
            meta.insert(k, v);
        }
    }
    snap.source_meta = Value::Object(meta);

    let stored_listings: Vec<ListingRecord> = annotated_sale
        .into_iter()
        .chain(annotated_rent)
        .filter(|r| r.excluded_reason != "community_mismatch")
        .collect();

    (snap, stored_listings)
}

pub fn compute_deltas(latest: Option<&DailySnapshot>, prev: Option<&DailySnapshot>) -> Value {
    let (Some(lat), Some(pr)) = (latest, prev) else {
        return json!({
            "yield_bps": Value::Null,
            "net_yield_bps": Value::Null,
            "sale_unit_pct": Value::Null,
            "rent_unit_pct": Value::Null,
            "payback_years_diff": Value::Null,
        });
    };

    let yield_bps = match (lat.annual_yield_pct, pr.annual_yield_pct) {
        (Some(a), Some(b)) => Some(round_digits((a - b) * 100.0, 1)),
        _ => None,
    };
    let net_yield_bps = match (lat.net_annual_yield_pct, pr.net_annual_yield_pct) {
        (Some(a), Some(b)) => Some(round_digits((a - b) * 100.0, 1)),
        _ => None,
    };
    let sale_unit_pct = match (lat.sale_unit_median, pr.sale_unit_median) {
        (Some(a), Some(b)) if b > 0.0 => Some(round_digits(((a - b) / b) * 100.0, 2)),
        _ => None,
    };
    let rent_unit_pct = match (lat.rent_unit_median, pr.rent_unit_median) {
        (Some(a), Some(b)) if b > 0.0 => Some(round_digits(((a - b) / b) * 100.0, 2)),
        _ => None,
    };
    let payback_years_diff = match (lat.payback_years, pr.payback_years) {
        (Some(a), Some(b)) => Some(round_digits(a - b, 2)),
        _ => None,
    };

    json!({
        "yield_bps": yield_bps,
        "net_yield_bps": net_yield_bps,
        "sale_unit_pct": sale_unit_pct,
        "rent_unit_pct": rent_unit_pct,
        "payback_years_diff": payback_years_diff,
    })
}

pub fn compute_source_breakdown(listings: &[ListingRecord]) -> Value {
    let mut sale_by_src: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut rent_by_src: BTreeMap<String, Vec<f64>> = BTreeMap::new();

    for r in listings {
        if !r.excluded_reason.is_empty() || r.is_outlier {
            continue;
        }
        let sid = canonical_source_id(&r.source).to_string();
        if r.listing_type == "sale" {
            if let Some(u) = r.unit_price_sqm {
                sale_by_src.entry(sid).or_default().push(u);
            }
        } else if r.listing_type == "rent" {
            if let Some(u) = r.rent_per_sqm_month {
                rent_by_src.entry(sid).or_default().push(u);
            }
        }
    }

    let mut all_ids: HashSet<String> = HashSet::new();
    all_ids.extend(sale_by_src.keys().cloned());
    all_ids.extend(rent_by_src.keys().cloned());

    let mut map = Map::new();
    for sid in all_ids {
        let s_vals = sale_by_src.get(&sid);
        let r_vals = rent_by_src.get(&sid);
        map.insert(
            sid.clone(),
            json!({
                "label": source_display_name(&sid),
                "sale_valid": s_vals.map(|v| v.len()).unwrap_or(0),
                "sale_unit_median": s_vals.and_then(|v| median_of(v)).map(|x| round_digits(x, 1)),
                "rent_valid": r_vals.map(|v| v.len()).unwrap_or(0),
                "rent_unit_median": r_vals.and_then(|v| median_of(v)).map(|x| round_digits(x, 2)),
            }),
        );
    }
    Value::Object(map)
}
