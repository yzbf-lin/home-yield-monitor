use super::{compute_net_yield, extract_bedroom_count, mean_of, median_of, round_digits};
use crate::models::{canonical_source_id, source_display_name, Community, CostParams, DailySnapshot, ListingRecord};
use chrono::{Datelike, Local, NaiveDate};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

static RE_YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(19[7-9]\d|20[0-3]\d)").unwrap());
static RE_FLOAT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+(?:\.\d+)?)").unwrap());

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct LeverageParams {
    pub down_payment_pct: f64,
    pub mortgage_rate_pct: f64,
    pub loan_years: u32,
    pub target_net_yield_pct: f64,
}

impl Default for LeverageParams {
    fn default() -> Self {
        Self {
            down_payment_pct: 20.0,
            mortgage_rate_pct: 3.05,
            loan_years: 30,
            target_net_yield_pct: 3.5,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LeverageMetrics {
    pub area_sqm: f64,
    pub effective_total_wan: Option<f64>,
    pub cash_invested_wan: Option<f64>,
    pub loan_amount_wan: Option<f64>,
    pub monthly_mortgage: Option<f64>,
    pub monthly_net_rent: Option<f64>,
    pub monthly_net_cashflow: Option<f64>,
    pub dscr: Option<f64>,
    pub cash_on_cash_pct: Option<f64>,
    pub target_buy_unit_for_yield: Option<f64>,
    pub target_buy_total_wan: Option<f64>,
    pub gap_to_target_pct: Option<f64>,
    pub breakeven_unit_for_dscr: Option<f64>,
    pub breakeven_total_wan: Option<f64>,
}

fn monthly_pmt_factor(annual_rate_pct: f64, loan_years: u32) -> f64 {
    let months = (loan_years.clamp(1, 40) * 12) as f64;
    let r = (annual_rate_pct.clamp(0.0, 20.0) / 100.0) / 12.0;
    if r <= 1e-9 {
        return 1.0 / months;
    }
    let pow = (1.0 + r).powf(months);
    (r * pow) / (pow - 1.0)
}

pub fn compute_leverage_metrics(
    sale_unit: Option<f64>,
    rent_unit: Option<f64>,
    area_sqm: f64,
    cost: CostParams,
    lev: LeverageParams,
) -> LeverageMetrics {
    let area = area_sqm.clamp(10.0, 1000.0);
    let mut out = LeverageMetrics {
        area_sqm: round_digits(area, 1),
        ..Default::default()
    };

    let (Some(su), Some(ru)) = (sale_unit, rent_unit) else {
        return out;
    };
    if su <= 0.0 || ru <= 0.0 {
        return out;
    }

    let disc = cost.sale_discount_pct.clamp(0.0, 50.0);
    let vac = cost.vacancy_months.clamp(0.0, 11.5);
    let hold = cost.annual_holding_cost_sqm.max(0.0);
    let tx = cost.tx_cost_pct.clamp(0.0, 50.0);
    let dp_pct = lev.down_payment_pct.clamp(10.0, 100.0);
    let target_y = lev.target_net_yield_pct.clamp(0.5, 20.0);

    let deal_unit = su * (1.0 - disc / 100.0);
    let eff_rent_annual = (ru * (12.0 - vac) - hold).max(0.0);

    let deal_total_yuan = deal_unit * area;
    let tx_yuan = deal_total_yuan * (tx / 100.0);
    let eff_total_yuan = deal_total_yuan + tx_yuan;
    let loan_yuan = deal_total_yuan * (1.0 - dp_pct / 100.0);
    let cash_invested_yuan = deal_total_yuan * (dp_pct / 100.0) + tx_yuan;

    let pmt_k = monthly_pmt_factor(lev.mortgage_rate_pct, lev.loan_years);
    let monthly_mortgage = loan_yuan * pmt_k;
    let monthly_net_rent = (eff_rent_annual * area) / 12.0;
    let monthly_cf = monthly_net_rent - monthly_mortgage;

    let dscr = if monthly_mortgage > 0.0 {
        Some(round_digits(monthly_net_rent / monthly_mortgage, 2))
    } else {
        None
    };
    let coc = if cash_invested_yuan > 0.0 {
        Some(round_digits(((monthly_cf * 12.0) / cash_invested_yuan) * 100.0, 2))
    } else {
        None
    };

    let factor_eff = (1.0 - disc / 100.0) * (1.0 + tx / 100.0);
    let target_buy_unit = if eff_rent_annual > 0.0 && factor_eff > 0.0 {
        Some(round_digits((eff_rent_annual / (target_y / 100.0)) / factor_eff, 0))
    } else {
        None
    };
    let target_buy_total = target_buy_unit.map(|u| round_digits((u * area) / 10_000.0, 1));
    let gap_to_target = target_buy_unit.map(|u| round_digits(((su - u) / su) * 100.0, 1));

    let loan_ratio = (1.0 - disc / 100.0) * (1.0 - dp_pct / 100.0);
    let breakeven_unit = if eff_rent_annual > 0.0 && loan_ratio > 1e-6 && pmt_k > 0.0 {
        let monthly_net_rent_sqm = eff_rent_annual / 12.0;
        Some(round_digits(monthly_net_rent_sqm / (loan_ratio * pmt_k), 0))
    } else {
        None
    };
    let breakeven_total = breakeven_unit.map(|u| round_digits((u * area) / 10_000.0, 1));

    out.effective_total_wan = Some(round_digits(eff_total_yuan / 10_000.0, 1));
    out.cash_invested_wan = Some(round_digits(cash_invested_yuan / 10_000.0, 1));
    out.loan_amount_wan = Some(round_digits(loan_yuan / 10_000.0, 1));
    out.monthly_mortgage = Some(round_digits(monthly_mortgage, 0));
    out.monthly_net_rent = Some(round_digits(monthly_net_rent, 0));
    out.monthly_net_cashflow = Some(round_digits(monthly_cf, 0));
    out.dscr = dscr;
    out.cash_on_cash_pct = coc;
    out.target_buy_unit_for_yield = target_buy_unit;
    out.target_buy_total_wan = target_buy_total;
    out.gap_to_target_pct = gap_to_target;
    out.breakeven_unit_for_dscr = breakeven_unit;
    out.breakeven_total_wan = breakeven_total;
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SampleConfidence {
    High,
    Medium,
    Low,
}

impl SampleConfidence {
    pub fn from_counts(sale_valid: i64, rent_valid: i64) -> Self {
        if sale_valid >= 5 && rent_valid >= 5 {
            Self::High
        } else if sale_valid >= 3 && rent_valid >= 3 {
            Self::Medium
        } else {
            Self::Low
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::High => "高置信",
            Self::Medium => "中置信",
            Self::Low => "低置信",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum YieldDriver {
    PriceDropDriven,
    RentRiseDriven,
    DoublePositive,
    PriceRiseDrag,
    RentDropDrag,
    DoubleNegative,
    Flat,
    Insufficient,
}

impl YieldDriver {
    pub fn classify(sale_pct: Option<f64>, rent_pct: Option<f64>, yield_bps: Option<f64>) -> Self {
        let (Some(sp), Some(rp), Some(yb)) = (sale_pct, rent_pct, yield_bps) else {
            return Self::Insufficient;
        };
        if yb.abs() < 2.0 && sp.abs() < 0.3 && rp.abs() < 0.3 {
            return Self::Flat;
        }
        if yb >= 2.0 {
            if sp <= -0.3 && rp >= 0.3 {
                Self::DoublePositive
            } else if (-sp) >= rp {
                Self::PriceDropDriven
            } else {
                Self::RentRiseDriven
            }
        } else if yb <= -2.0 {
            if sp >= 0.3 && rp <= -0.3 {
                Self::DoubleNegative
            } else if sp >= (-rp) {
                Self::PriceRiseDrag
            } else {
                Self::RentDropDrag
            }
        } else {
            Self::Flat
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PriceDropDriven => "跌价驱动",
            Self::RentRiseDriven => "涨租驱动",
            Self::DoublePositive => "跌价+涨租双利好",
            Self::PriceRiseDrag => "涨价摊薄",
            Self::RentDropDrag => "降租拖累",
            Self::DoubleNegative => "涨价+降租双承压",
            Self::Flat => "基本持平",
            Self::Insufficient => "首日基准",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListingDynamicMeta {
    pub listing_key: String,
    pub listing_type: String,
    pub first_seen_date: String,
    pub days_on_market: i64,
    pub is_new: bool,
    pub previous_price: Option<f64>,
    pub current_price: Option<f64>,
    pub price_change: Option<f64>,
    pub price_change_pct: Option<f64>,
    pub total_drop_pct: Option<f64>,
    pub price_cut_count: usize,
    pub discount_vs_median_pct: Option<f64>,
    pub listing_gross_yield_pct: Option<f64>,
    pub listing_net_yield_pct: Option<f64>,
    pub is_bargain: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PriceCutEvent {
    pub community_id: i64,
    pub display_name: String,
    pub district: String,
    pub listing_type: String,
    pub source: String,
    pub source_label: String,
    pub source_listing_id: String,
    pub title: String,
    pub rooms: String,
    pub area_sqm: Option<f64>,
    pub previous_price: f64,
    pub current_price: f64,
    pub drop_amount: f64,
    pub drop_pct: f64,
    pub total_drop_pct: Option<f64>,
    pub price_cut_count: usize,
    pub days_on_market: i64,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BargainOpportunity {
    pub community_id: i64,
    pub display_name: String,
    pub district: String,
    pub source: String,
    pub source_label: String,
    pub source_listing_id: String,
    pub title: String,
    pub rooms: String,
    pub area_sqm: Option<f64>,
    pub total_price_wan: Option<f64>,
    pub unit_price_sqm: f64,
    pub community_median_unit: f64,
    pub discount_vs_median_pct: f64,
    pub listing_gross_yield_pct: Option<f64>,
    pub listing_net_yield_pct: Option<f64>,
    pub days_on_market: i64,
    pub is_new: bool,
    pub price_cut_count: usize,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommunityDynamics {
    pub latest_date: String,
    pub prev_date: Option<String>,
    pub has_prev_snapshot: bool,
    #[serde(default)]
    pub prev_sale_tracked: usize,
    pub new_sale_count: usize,
    pub removed_sale_count: usize,
    pub net_sale_delta: i64,
    pub new_rent_count: usize,
    pub removed_rent_count: usize,
    pub net_rent_delta: i64,
    pub price_cut_count: usize,
    pub price_hike_count: usize,
    pub cut_to_hike_ratio: Option<f64>,
    pub avg_sale_dom_days: Option<f64>,
    pub median_sale_dom_days: Option<f64>,
    pub avg_rent_dom_days: Option<f64>,
    pub sale_to_rent_ratio: Option<f64>,
    pub dispersion_pct: Option<f64>,
    pub sample_confidence: SampleConfidence,
    pub sample_confidence_label: String,
    pub yield_driver: YieldDriver,
    pub yield_driver_label: String,
    pub sale_unit_chg_pct: Option<f64>,
    pub rent_unit_chg_pct: Option<f64>,
    pub yield_delta_bps: Option<f64>,
    pub drawdown_30d_pct: Option<f64>,
    pub listing_meta: HashMap<String, ListingDynamicMeta>,
    pub price_cuts: Vec<PriceCutEvent>,
    pub bargains: Vec<BargainOpportunity>,
}

fn days_between_iso(start: &str, end: &str) -> i64 {
    let (Ok(d1), Ok(d2)) = (
        NaiveDate::parse_from_str(start, "%Y-%m-%d"),
        NaiveDate::parse_from_str(end, "%Y-%m-%d"),
    ) else {
        return 1;
    };
    ((d2 - d1).num_days() + 1).max(1)
}

pub(crate) fn listing_tracking_key(rec: &ListingRecord) -> String {
    format!(
        "{}:{}:{}",
        rec.listing_type,
        canonical_source_id(&rec.source),
        rec.source_listing_id
    )
}

fn primary_price_of(rec: &ListingRecord) -> Option<f64> {
    if rec.listing_type == "sale" {
        rec.total_price_wan.or(rec.unit_price_sqm)
    } else {
        rec.monthly_rent.or(rec.rent_per_sqm_month)
    }
}

pub fn compute_community_dynamics(
    community: &Community,
    history: &[DailySnapshot],
    recent_listings: &[ListingRecord],
    min_bargain_discount_pct: f64,
) -> CommunityDynamics {
    let latest_snap = history.last();
    let prev_snap = if history.len() >= 2 {
        Some(&history[history.len() - 2])
    } else {
        None
    };

    let latest_date = latest_snap
        .map(|s| s.snapshot_date.clone())
        .unwrap_or_default();
    let prev_date = prev_snap.map(|s| s.snapshot_date.clone());

    let sale_valid = latest_snap.map(|s| s.sale_count_valid).unwrap_or(0);
    let rent_valid = latest_snap.map(|s| s.rent_count_valid).unwrap_or(0);
    let sample_confidence = SampleConfidence::from_counts(sale_valid, rent_valid);

    let sale_unit_chg_pct = match (
        latest_snap.and_then(|s| s.sale_unit_median),
        prev_snap.and_then(|s| s.sale_unit_median),
    ) {
        (Some(a), Some(b)) if b > 0.0 => Some(round_digits(((a - b) / b) * 100.0, 2)),
        _ => None,
    };
    let rent_unit_chg_pct = match (
        latest_snap.and_then(|s| s.rent_unit_median),
        prev_snap.and_then(|s| s.rent_unit_median),
    ) {
        (Some(a), Some(b)) if b > 0.0 => Some(round_digits(((a - b) / b) * 100.0, 2)),
        _ => None,
    };
    let yield_delta_bps = match (
        latest_snap.and_then(|s| s.annual_yield_pct),
        prev_snap.and_then(|s| s.annual_yield_pct),
    ) {
        (Some(a), Some(b)) => Some(round_digits((a - b) * 100.0, 1)),
        _ => None,
    };
    let yield_driver = YieldDriver::classify(sale_unit_chg_pct, rent_unit_chg_pct, yield_delta_bps);

    let dispersion_pct = latest_snap.and_then(|s| {
        let (Some(p25), Some(p75), Some(med)) =
            (s.sale_unit_p25, s.sale_unit_p75, s.sale_unit_median)
        else {
            return None;
        };
        if med > 0.0 {
            Some(round_digits(((p75 - p25) / med) * 100.0, 1))
        } else {
            None
        }
    });

    let sale_to_rent_ratio = if rent_valid > 0 {
        Some(round_digits(sale_valid as f64 / rent_valid as f64, 2))
    } else {
        None
    };

    let drawdown_30d_pct = latest_snap.and_then(|lat| {
        let cur = lat.sale_unit_median?;
        if cur <= 0.0 || history.len() < 2 {
            return None;
        }
        let max_val = history
            .iter()
            .rev()
            .take(30)
            .filter_map(|h| h.sale_unit_median)
            .fold(0.0_f64, f64::max);
        if max_val > 0.0 {
            Some(round_digits(((max_val - cur) / max_val) * 100.0, 2))
        } else {
            None
        }
    });

    let mut by_date: BTreeMap<String, Vec<&ListingRecord>> = BTreeMap::new();
    for rec in recent_listings {
        if !rec.excluded_reason.is_empty() {
            continue;
        }
        if let Some(ref d) = rec.snapshot_date {
            by_date.entry(d.clone()).or_default().push(rec);
        }
    }

    let dates: Vec<String> = by_date.keys().cloned().collect();
    let eff_latest_date = if !latest_date.is_empty() && by_date.contains_key(&latest_date) {
        latest_date.clone()
    } else {
        dates.last().cloned().unwrap_or_else(|| latest_date.clone())
    };
    let eff_prev_date = dates
        .iter()
        .rev()
        .find(|d| **d < eff_latest_date)
        .cloned();

    let mut per_listing_hist: HashMap<String, Vec<(&str, f64)>> = HashMap::new();
    for (d, recs) in &by_date {
        let mut seen_on_day = HashSet::new();
        for rec in recs {
            let k = listing_tracking_key(rec);
            if !seen_on_day.insert(k.clone()) {
                continue;
            }
            if let Some(p) = primary_price_of(rec) {
                per_listing_hist.entry(k).or_default().push((d.as_str(), p));
            }
        }
    }

    let prev_sale_keys: HashSet<String> = eff_prev_date
        .as_ref()
        .and_then(|d| by_date.get(d))
        .map(|recs| {
            recs.iter()
                .filter(|r| r.listing_type == "sale")
                .map(|r| listing_tracking_key(r))
                .collect()
        })
        .unwrap_or_default();
    let prev_rent_keys: HashSet<String> = eff_prev_date
        .as_ref()
        .and_then(|d| by_date.get(d))
        .map(|recs| {
            recs.iter()
                .filter(|r| r.listing_type == "rent")
                .map(|r| listing_tracking_key(r))
                .collect()
        })
        .unwrap_or_default();

    let cur_recs = by_date
        .get(&eff_latest_date)
        .cloned()
        .unwrap_or_default();
    let cur_sale_keys: HashSet<String> = cur_recs
        .iter()
        .filter(|r| r.listing_type == "sale")
        .map(|r| listing_tracking_key(r))
        .collect();
    let cur_rent_keys: HashSet<String> = cur_recs
        .iter()
        .filter(|r| r.listing_type == "rent")
        .map(|r| listing_tracking_key(r))
        .collect();

    let has_prev_listings = eff_prev_date.is_some();
    let new_sale_count = if has_prev_listings {
        cur_sale_keys.difference(&prev_sale_keys).count()
    } else {
        0
    };
    let removed_sale_count = if has_prev_listings {
        prev_sale_keys.difference(&cur_sale_keys).count()
    } else {
        0
    };
    let new_rent_count = if has_prev_listings {
        cur_rent_keys.difference(&prev_rent_keys).count()
    } else {
        0
    };
    let removed_rent_count = if has_prev_listings {
        prev_rent_keys.difference(&cur_rent_keys).count()
    } else {
        0
    };

    let sale_median = latest_snap.and_then(|s| s.sale_unit_median);
    let sale_p25 = latest_snap.and_then(|s| s.sale_unit_p25);
    let rent_median = latest_snap.and_then(|s| s.rent_unit_median);

    let mut listing_meta: HashMap<String, ListingDynamicMeta> = HashMap::new();
    let mut price_cuts: Vec<PriceCutEvent> = Vec::new();
    let mut bargains: Vec<BargainOpportunity> = Vec::new();
    let mut sale_doms: Vec<f64> = Vec::new();
    let mut rent_doms: Vec<f64> = Vec::new();
    let mut price_cut_count = 0usize;
    let mut price_hike_count = 0usize;
    let bargain_floor = min_bargain_discount_pct.clamp(3.0, 40.0);

    let mut seen_cur = HashSet::new();
    for rec in &cur_recs {
        let key = listing_tracking_key(rec);
        if !seen_cur.insert(key.clone()) {
            continue;
        }
        let hist = per_listing_hist.get(&key);
        let first_seen = hist
            .and_then(|h| h.first().map(|(d, _)| (*d).to_string()))
            .unwrap_or_else(|| eff_latest_date.clone());
        let dom = days_between_iso(&first_seen, &eff_latest_date);
        if rec.listing_type == "sale" {
            sale_doms.push(dom as f64);
        } else if rec.listing_type == "rent" {
            rent_doms.push(dom as f64);
        }

        let cur_price = primary_price_of(rec);
        let prev_price = hist
            .and_then(|h| if h.len() >= 2 { Some(h[h.len() - 2].1) } else { None });
        let init_price = hist.and_then(|h| h.first().map(|(_, p)| *p));

        let mut cuts_n = 0usize;
        if let Some(h) = hist {
            for win in h.windows(2) {
                if win[1].1 + 1e-6 < win[0].1 {
                    cuts_n += 1;
                }
            }
        }

        let (price_change, price_change_pct) = match (cur_price, prev_price) {
            (Some(c), Some(p)) if p > 0.0 => {
                let diff = round_digits(c - p, 2);
                let pct = round_digits(((c - p) / p) * 100.0, 2);
                (Some(diff), Some(pct))
            }
            _ => (None, None),
        };
        let total_drop_pct = match (cur_price, init_price) {
            (Some(c), Some(init)) if init > 0.0 && c + 1e-6 < init => {
                Some(round_digits(((init - c) / init) * 100.0, 2))
            }
            _ => None,
        };

        if let (Some(c), Some(p), Some(pct)) = (cur_price, prev_price, price_change_pct) {
            if pct <= -0.5 {
                price_cut_count += 1;
                let src_id = canonical_source_id(&rec.source);
                price_cuts.push(PriceCutEvent {
                    community_id: community.id.unwrap_or(0),
                    display_name: community.display_name.clone(),
                    district: community.district.clone(),
                    listing_type: rec.listing_type.clone(),
                    source: src_id.to_string(),
                    source_label: source_display_name(src_id).to_string(),
                    source_listing_id: rec.source_listing_id.clone(),
                    title: rec.title.clone(),
                    rooms: rec.rooms.clone(),
                    area_sqm: rec.area_sqm,
                    previous_price: round_digits(p, 2),
                    current_price: round_digits(c, 2),
                    drop_amount: round_digits(p - c, 2),
                    drop_pct: round_digits(-pct, 2),
                    total_drop_pct,
                    price_cut_count: cuts_n.max(1),
                    days_on_market: dom,
                    url: rec.url.clone(),
                });
            } else if pct >= 0.5 {
                price_hike_count += 1;
            }
        }

        let is_new = has_prev_listings
            && if rec.listing_type == "sale" {
                !prev_sale_keys.contains(&key)
            } else {
                !prev_rent_keys.contains(&key)
            };

        let mut discount_vs_median_pct = None;
        let mut listing_gross_yield_pct = None;
        let mut listing_net_yield_pct = None;
        let mut is_bargain = false;

        if rec.listing_type == "sale" {
            if let (Some(up), Some(med)) = (rec.unit_price_sqm, sale_median) {
                if up > 0.0 && med > 0.0 {
                    let disc = round_digits(((med - up) / med) * 100.0, 1);
                    discount_vs_median_pct = Some(disc);
                    if let Some(rm) = rent_median {
                        if rm > 0.0 {
                            listing_gross_yield_pct =
                                Some(round_digits((rm * 12.0 / up) * 100.0, 2));
                            let net = compute_net_yield(
                                Some(up),
                                Some(rm),
                                community.sale_discount_pct,
                                community.vacancy_months,
                                community.annual_holding_cost_sqm,
                                community.tx_cost_pct,
                            );
                            listing_net_yield_pct =
                                net.net_annual_yield_pct.map(|v| round_digits(v, 2));
                        }
                    }

                    let below_p25 = sale_p25
                        .map(|p25| up <= p25 * 0.97)
                        .unwrap_or(false);
                    if !rec.is_outlier && sale_valid >= 3 && (disc >= bargain_floor || (disc >= 6.0 && below_p25)) {
                        is_bargain = true;
                        let src_id = canonical_source_id(&rec.source);
                        bargains.push(BargainOpportunity {
                            community_id: community.id.unwrap_or(0),
                            display_name: community.display_name.clone(),
                            district: community.district.clone(),
                            source: src_id.to_string(),
                            source_label: source_display_name(src_id).to_string(),
                            source_listing_id: rec.source_listing_id.clone(),
                            title: rec.title.clone(),
                            rooms: rec.rooms.clone(),
                            area_sqm: rec.area_sqm,
                            total_price_wan: rec.total_price_wan,
                            unit_price_sqm: round_digits(up, 0),
                            community_median_unit: round_digits(med, 0),
                            discount_vs_median_pct: disc,
                            listing_gross_yield_pct,
                            listing_net_yield_pct,
                            days_on_market: dom,
                            is_new,
                            price_cut_count: cuts_n,
                            url: rec.url.clone(),
                        });
                    }
                }
            }
        }

        listing_meta.insert(
            key.clone(),
            ListingDynamicMeta {
                listing_key: key,
                listing_type: rec.listing_type.clone(),
                first_seen_date: first_seen,
                days_on_market: dom,
                is_new,
                previous_price: prev_price.map(|v| round_digits(v, 2)),
                current_price: cur_price.map(|v| round_digits(v, 2)),
                price_change,
                price_change_pct,
                total_drop_pct,
                price_cut_count: cuts_n,
                discount_vs_median_pct,
                listing_gross_yield_pct,
                listing_net_yield_pct,
                is_bargain,
            },
        );
    }

    price_cuts.sort_by(|a, b| b.drop_pct.total_cmp(&a.drop_pct));
    bargains.sort_by(|a, b| {
        b.discount_vs_median_pct
            .total_cmp(&a.discount_vs_median_pct)
            .then_with(|| {
                b.listing_net_yield_pct
                    .unwrap_or(0.0)
                    .total_cmp(&a.listing_net_yield_pct.unwrap_or(0.0))
            })
    });

    let cut_to_hike_ratio = if price_hike_count > 0 {
        Some(round_digits(
            price_cut_count as f64 / price_hike_count as f64,
            2,
        ))
    } else if price_cut_count > 0 {
        Some(price_cut_count as f64)
    } else {
        None
    };

    CommunityDynamics {
        latest_date: eff_latest_date,
        prev_date: eff_prev_date.or(prev_date),
        has_prev_snapshot: has_prev_listings || prev_snap.is_some(),
        prev_sale_tracked: prev_sale_keys.len(),
        new_sale_count,
        removed_sale_count,
        net_sale_delta: new_sale_count as i64 - removed_sale_count as i64,
        new_rent_count,
        removed_rent_count,
        net_rent_delta: new_rent_count as i64 - removed_rent_count as i64,
        price_cut_count,
        price_hike_count,
        cut_to_hike_ratio,
        avg_sale_dom_days: mean_of(&sale_doms).map(|v| round_digits(v, 1)),
        median_sale_dom_days: median_of(&sale_doms).map(|v| round_digits(v, 1)),
        avg_rent_dom_days: mean_of(&rent_doms).map(|v| round_digits(v, 1)),
        sale_to_rent_ratio,
        dispersion_pct,
        sample_confidence,
        sample_confidence_label: sample_confidence.label().to_string(),
        yield_driver,
        yield_driver_label: yield_driver.label().to_string(),
        sale_unit_chg_pct,
        rent_unit_chg_pct,
        yield_delta_bps,
        drawdown_30d_pct,
        listing_meta,
        price_cuts,
        bargains,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoomCohortRow {
    pub bucket: String,
    pub room_order: i32,
    pub sale_count: usize,
    pub rent_count: usize,
    pub avg_area_sqm: Option<f64>,
    pub sale_unit_median: Option<f64>,
    pub rent_unit_median: Option<f64>,
    pub gross_yield_pct: Option<f64>,
    pub net_yield_pct: Option<f64>,
}

pub fn compute_room_breakdown(community: &Community, listings: &[ListingRecord]) -> Vec<RoomCohortRow> {
    let mut sale_by_room: BTreeMap<i32, Vec<&ListingRecord>> = BTreeMap::new();
    let mut rent_by_room: BTreeMap<i32, Vec<&ListingRecord>> = BTreeMap::new();

    for rec in listings {
        if !rec.excluded_reason.is_empty() || rec.is_outlier {
            continue;
        }
        let Some(beds) = extract_bedroom_count(&rec.rooms, &rec.title) else {
            continue;
        };
        let bucket_key = beds.clamp(1, 4);
        if rec.listing_type == "sale" {
            sale_by_room.entry(bucket_key).or_default().push(rec);
        } else if rec.listing_type == "rent" {
            rent_by_room.entry(bucket_key).or_default().push(rec);
        }
    }

    let mut keys: Vec<i32> = sale_by_room
        .keys()
        .chain(rent_by_room.keys())
        .copied()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    keys.sort();

    keys.into_iter()
        .map(|k| {
            let s_list = sale_by_room.get(&k).cloned().unwrap_or_default();
            let r_list = rent_by_room.get(&k).cloned().unwrap_or_default();
            let s_units: Vec<f64> = s_list.iter().filter_map(|r| r.unit_price_sqm).collect();
            let r_units: Vec<f64> = r_list.iter().filter_map(|r| r.rent_per_sqm_month).collect();
            let areas: Vec<f64> = s_list
                .iter()
                .chain(r_list.iter())
                .filter_map(|r| r.area_sqm)
                .collect();

            let s_med = median_of(&s_units).map(|v| round_digits(v, 0));
            let r_med = median_of(&r_units).map(|v| round_digits(v, 2));
            let gross = match (s_med, r_med) {
                (Some(s), Some(r)) if s > 0.0 && r > 0.0 => {
                    Some(round_digits((r * 12.0 / s) * 100.0, 2))
                }
                _ => None,
            };
            let net = compute_net_yield(
                s_med,
                r_med,
                community.sale_discount_pct,
                community.vacancy_months,
                community.annual_holding_cost_sqm,
                community.tx_cost_pct,
            )
            .net_annual_yield_pct
            .map(|v| round_digits(v, 2));

            let label = if k >= 4 {
                "4室及以上".to_string()
            } else {
                format!("{k}室")
            };
            RoomCohortRow {
                bucket: label,
                room_order: k,
                sale_count: s_list.len(),
                rent_count: r_list.len(),
                avg_area_sqm: mean_of(&areas).map(|v| round_digits(v, 1)),
                sale_unit_median: s_med,
                rent_unit_median: r_med,
                gross_yield_pct: gross,
                net_yield_pct: net,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PropertyRightsKind {
    Residential70,
    Commercial40,
    Mixed,
    Unknown,
}

impl PropertyRightsKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Residential70 => "70年住宅",
            Self::Commercial40 => "40年商住/公寓",
            Self::Mixed => "综合/商住混合",
            Self::Unknown => "待确认产权",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiquidityMetrics {
    pub deal_count_90d: Option<i64>,
    pub deal_avg_price_sqm: Option<f64>,
    pub listing_to_deal_spread_pct: Option<f64>,
    pub months_of_inventory: Option<f64>,
    pub lj_sale_supply: Option<i64>,
    pub lj_rent_supply: Option<i64>,
    pub turnover_rate_pct: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetQualityProfile {
    pub build_year: Option<i32>,
    pub building_age_years: Option<i32>,
    pub property_rights: PropertyRightsKind,
    pub property_rights_label: String,
    pub property_fee_sqm: Option<f64>,
    pub total_households: Option<i64>,
    pub district_12m_change_pct: Option<f64>,
    pub risk_flags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompositeAssetScore {
    pub total_score: f64,
    pub grade: String,
    pub yield_score: f64,
    pub liquidity_score: f64,
    pub durability_score: f64,
    pub summary: String,
    pub liquidity: LiquidityMetrics,
    pub quality: AssetQualityProfile,
}

fn parse_first_year(raw: &str) -> Option<i32> {
    RE_YEAR
        .captures(raw)
        .and_then(|c| c[1].parse::<i32>().ok())
}

fn parse_first_float(raw: &str) -> Option<f64> {
    RE_FLOAT
        .captures(raw)
        .and_then(|c| c[1].parse::<f64>().ok())
}

fn infer_property_rights(community: &Community, bm: Option<&Value>) -> PropertyRightsKind {
    let bm_rights = bm
        .and_then(|b| b.get("property_rights").and_then(|v| v.as_str()))
        .unwrap_or("")
        .to_lowercase();
    let bm_type = bm
        .and_then(|b| b.get("property_type").and_then(|v| v.as_str()))
        .unwrap_or("")
        .to_lowercase();
    let structured = format!(
        "{} {} {}",
        bm_rights,
        bm_type,
        community.display_name.to_lowercase()
    );
    let has_commercial = |s: &str| {
        s.contains("40年")
            || s.contains("50年")
            || s.contains("商住")
            || s.contains("soho")
            || s.contains("loft")
            || s.contains("商业办公")
            || s.contains("公寓")
    };
    let has_residential = |s: &str| {
        s.contains("70年")
            || s.contains("普通住宅")
            || s.contains("商品房")
            || s.contains("住宅")
    };

    if community.property_segment == "apartment" {
        return PropertyRightsKind::Commercial40;
    }
    if has_commercial(&structured) {
        if structured.contains("70年") && !structured.contains("40年") {
            return PropertyRightsKind::Residential70;
        }
        return PropertyRightsKind::Commercial40;
    }
    if community.property_segment == "residential"
        || community.property_segment == "villa"
        || has_residential(&structured)
    {
        return PropertyRightsKind::Residential70;
    }
    if structured.contains("综合") {
        return PropertyRightsKind::Mixed;
    }

    let notes_lc = community.notes.to_lowercase();
    if has_commercial(&notes_lc) && !(notes_lc.contains("70年") && !notes_lc.contains("40年")) {
        return PropertyRightsKind::Commercial40;
    }
    if has_residential(&notes_lc) {
        return PropertyRightsKind::Residential70;
    }
    if notes_lc.contains("综合") {
        return PropertyRightsKind::Mixed;
    }
    PropertyRightsKind::Unknown
}

pub fn compute_asset_assessment(
    community: &Community,
    latest: Option<&DailySnapshot>,
    dynamics: &CommunityDynamics,
    district_12m_change_pct: Option<f64>,
) -> CompositeAssetScore {
    let bm = latest.and_then(|s| s.source_meta.get("benchmark"));
    let lj = latest.and_then(|s| s.source_meta.get("lianjia"));

    let deal_count_90d = latest
        .and_then(|s| s.lj_deal_count)
        .filter(|&n| n > 0)
        .or_else(|| {
            bm.and_then(|b| b.get("deal_count_90d").and_then(|v| v.as_i64()))
                .filter(|&n| n > 0)
        });
    let deal_avg_price_sqm = lj
        .and_then(|l| l.get("deal_avg_price_sqm").and_then(|v| v.as_f64()))
        .or_else(|| bm.and_then(|b| b.get("deal_avg_price_sqm").and_then(|v| v.as_f64())))
        .filter(|&p| p > 500.0);
    let ref_price_for_spread = deal_avg_price_sqm
        .or_else(|| latest.and_then(|s| s.fang_benchmark_price).filter(|&p| p > 500.0));

    let sale_med = latest.and_then(|s| s.sale_unit_median);
    let listing_to_deal_spread_pct = match (sale_med, ref_price_for_spread) {
        (Some(list_p), Some(ref_p)) if list_p > 0.0 => {
            Some(round_digits(((list_p - ref_p) / list_p) * 100.0, 1))
        }
        _ => None,
    };

    let lj_sale_supply = latest.and_then(|s| s.lj_sale_count).filter(|&n| n > 0);
    let lj_rent_supply = latest.and_then(|s| s.lj_rent_count).filter(|&n| n > 0);
    let supply_base = lj_sale_supply.or_else(|| {
        latest
            .map(|s| s.sale_count_valid)
            .filter(|&n| n > 0)
    });
    let months_of_inventory = match (supply_base, deal_count_90d) {
        (Some(sup), Some(deals)) if deals > 0 => {
            let monthly_deals = deals as f64 / 3.0;
            Some(round_digits(sup as f64 / monthly_deals, 1))
        }
        _ => None,
    };

    let turnover_rate_pct = if dynamics.has_prev_snapshot && dynamics.prev_sale_tracked > 0 {
        Some(round_digits(
            (dynamics.removed_sale_count as f64 / dynamics.prev_sale_tracked as f64) * 100.0,
            1,
        ))
    } else {
        None
    };

    let build_year = bm
        .and_then(|b| b.get("build_year").and_then(|v| v.as_str()))
        .and_then(parse_first_year);
    let cur_year = Local::now().year();
    let building_age_years = build_year.map(|y| (cur_year - y).max(0));
    let property_rights = infer_property_rights(community, bm);
    let property_fee_sqm = bm
        .and_then(|b| b.get("property_fee").and_then(|v| v.as_str()))
        .and_then(parse_first_float)
        .filter(|&f| f > 0.0 && f < 50.0)
        .map(|v| round_digits(v, 2));
    let total_households = bm
        .and_then(|b| b.get("total_households").and_then(|v| v.as_str()))
        .and_then(parse_first_float)
        .map(|v| v.round() as i64)
        .filter(|&n| n > 0);

    // 1. Yield sub-score (0..40)
    let net_y = latest.and_then(|s| s.net_annual_yield_pct);
    let yield_score = match net_y {
        Some(ny) => {
            // 1.0% -> 4pt, 2.0% -> 14pt, 3.1% -> 26pt, 4.0% -> 35pt, >=4.8% -> 40pt
            ((ny - 0.6) * 9.6).clamp(0.0, 40.0)
        }
        None => 0.0,
    };

    // 2. Liquidity sub-score (0..30)
    let mut liq = 0.0_f64;
    liq += match dynamics.sample_confidence {
        SampleConfidence::High => 11.0,
        SampleConfidence::Medium => 7.5,
        SampleConfidence::Low => 3.5,
    };
    if let Some(moi) = months_of_inventory {
        liq += if moi <= 10.0 {
            10.0
        } else if moi <= 18.0 {
            7.0
        } else if moi <= 28.0 {
            4.0
        } else {
            1.5
        };
    } else if let Some(ratio) = dynamics.sale_to_rent_ratio {
        liq += if (0.5..=2.5).contains(&ratio) {
            7.5
        } else if ratio <= 4.5 {
            5.0
        } else {
            2.5
        };
    } else {
        liq += 4.0;
    }
    if let Some(disp) = dynamics.dispersion_pct {
        liq += if disp <= 15.0 {
            9.0
        } else if disp <= 28.0 {
            6.5
        } else if disp <= 40.0 {
            4.0
        } else {
            1.5
        };
    } else {
        liq += 4.5;
    }
    let liquidity_score = liq.clamp(0.0, 30.0);

    // 3. Durability / asset quality sub-score (0..30)
    let mut dur = 0.0_f64;
    dur += match property_rights {
        PropertyRightsKind::Residential70 => 11.0,
        PropertyRightsKind::Mixed => 7.0,
        PropertyRightsKind::Unknown => 7.5,
        PropertyRightsKind::Commercial40 => 4.0,
    };
    dur += match building_age_years {
        Some(age) if age <= 10 => 9.0,
        Some(age) if age <= 18 => 7.0,
        Some(age) if age <= 25 => 4.5,
        Some(_) => 2.0,
        None => 5.5,
    };
    dur += match total_households {
        Some(n) if n >= 1000 => 4.0,
        Some(n) if n >= 400 => 3.0,
        Some(_) => 2.0,
        None => 2.5,
    };
    dur += match district_12m_change_pct {
        Some(chg) if chg >= -2.0 => 6.0,
        Some(chg) if chg >= -6.0 => 4.5,
        Some(chg) if chg >= -10.0 => 3.0,
        Some(_) => 1.5,
        None => 3.5,
    };
    let durability_score = dur.clamp(0.0, 30.0);

    let total_score = round_digits(yield_score + liquidity_score + durability_score, 1);
    let grade = if total_score >= 78.0 {
        "A"
    } else if total_score >= 64.0 {
        "B"
    } else if total_score >= 50.0 {
        "C"
    } else {
        "D"
    }
    .to_string();

    let mut risk_flags: Vec<String> = Vec::new();
    if property_rights == PropertyRightsKind::Commercial40 {
        risk_flags.push("40年商住/公寓：转手税费偏高且通常不可公积金长贷".to_string());
    }
    if let Some(age) = building_age_years {
        if age >= 22 {
            risk_flags.push(format!("房龄约 {age} 年：面临折旧加速与贷款年限受限"));
        }
    }
    if let Some(moi) = months_of_inventory {
        if moi > 24.0 {
            risk_flags.push(format!("静态去化周期约 {moi:.1} 个月：二手变现偏慢"));
        }
    }
    if dynamics.sample_confidence == SampleConfidence::Low {
        risk_flags.push("有效挂牌样本偏少：中位价格与租售比置信度较低".to_string());
    }
    if let Some(disp) = dynamics.dispersion_pct {
        if disp > 35.0 {
            risk_flags.push(format!("报价离散度 {disp:.1}%：楼栋/装修/期数分化较大"));
        }
    }
    if let Some(chg) = district_12m_change_pct {
        if chg <= -8.0 {
            risk_flags.push(format!("所在区域近12月均价下行 {chg:.1}%：需留足安全边际"));
        }
    }
    if dynamics.yield_driver == YieldDriver::PriceDropDriven {
        if let Some(sp) = dynamics.sale_unit_chg_pct {
            if sp <= -3.0 {
                risk_flags.push("近期租售比走高主要由挂牌跌价驱动：注意区分企稳与阴跌".to_string());
            }
        }
    }

    let summary = match grade.as_str() {
        "A" => "收益、流动性与资产质地均衡，可优先跟踪笋盘买点",
        "B" => "综合表现良好，结合杠杆现金流与单套折价筛选切入时机",
        "C" => "存在收益偏低、流动性一般或质地短板，宜提高安全边际",
        _ => "风险因子或样本短板较明显，建议仅作观察对照",
    }
    .to_string();

    CompositeAssetScore {
        total_score,
        grade,
        yield_score: round_digits(yield_score, 1),
        liquidity_score: round_digits(liquidity_score, 1),
        durability_score: round_digits(durability_score, 1),
        summary,
        liquidity: LiquidityMetrics {
            deal_count_90d,
            deal_avg_price_sqm,
            listing_to_deal_spread_pct,
            months_of_inventory,
            lj_sale_supply,
            lj_rent_supply,
            turnover_rate_pct,
        },
        quality: AssetQualityProfile {
            build_year,
            building_age_years,
            property_rights,
            property_rights_label: property_rights.label().to_string(),
            property_fee_sqm,
            total_households,
            district_12m_change_pct,
            risk_flags,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::default_cost_params;
    use serde_json::json;

    fn sample_community(segment: &str) -> Community {
        let cost = default_cost_params(segment);
        Community {
            id: Some(1),
            display_name: "测试小区".to_string(),
            province: "福建".to_string(),
            city: "福州".to_string(),
            city_code: "fz".to_string(),
            district: "高新区".to_string(),
            search_keyword: "测试小区".to_string(),
            fang_newcode: String::new(),
            source_preference: String::new(),
            match_keywords: vec![],
            exclude_keywords: vec![],
            property_segment: segment.to_string(),
            min_area: None,
            max_area: None,
            room_counts: vec![],
            title_include_keywords: vec![],
            title_exclude_keywords: vec![],
            dedup_similar: true,
            sale_discount_pct: cost.sale_discount_pct,
            vacancy_months: cost.vacancy_months,
            annual_holding_cost_sqm: cost.annual_holding_cost_sqm,
            tx_cost_pct: cost.tx_cost_pct,
            enabled: true,
            notes: String::new(),
            latitude: None,
            longitude: None,
            geo_source: String::new(),
            geo_address: String::new(),
            geo_bizcircle: String::new(),
            geo_updated_at: String::new(),
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn leverage_calculator_computes_dscr_coc_and_target_buy_price() {
        let cost = default_cost_params("residential");
        let lev = LeverageParams {
            down_payment_pct: 20.0,
            mortgage_rate_pct: 3.05,
            loan_years: 30,
            target_net_yield_pct: 3.5,
        };
        let res = compute_leverage_metrics(Some(12000.0), Some(38.0), 90.0, cost, lev);
        assert!(res.monthly_mortgage.unwrap() > 3000.0);
        assert!(res.monthly_net_rent.unwrap() > 2800.0);
        assert!(res.dscr.unwrap() > 0.7 && res.dscr.unwrap() < 1.2);
        let target_u = res.target_buy_unit_for_yield.unwrap();
        let verify_net = compute_net_yield(
            Some(target_u),
            Some(38.0),
            cost.sale_discount_pct,
            cost.vacancy_months,
            cost.annual_holding_cost_sqm,
            cost.tx_cost_pct,
        );
        assert!((verify_net.net_annual_yield_pct.unwrap() - 3.5).abs() < 0.05);
        assert!(res.breakeven_unit_for_dscr.unwrap() > 0.0);
    }

    #[test]
    fn community_dynamics_detects_price_cuts_dom_inventory_and_bargains() {
        let comm = sample_community("residential");
        let mut s1 = DailySnapshot::new_empty(1, "2026-12-01".into(), "2026-12-01T09:00:00".into());
        s1.sale_count_valid = 5;
        s1.rent_count_valid = 5;
        s1.sale_unit_median = Some(15000.0);
        s1.rent_unit_median = Some(40.0);
        s1.annual_yield_pct = Some(3.20);
        s1.net_annual_yield_pct = Some(2.90);

        let mut s2 = DailySnapshot::new_empty(1, "2026-12-08".into(), "2026-12-08T09:00:00".into());
        s2.sale_count_valid = 5;
        s2.rent_count_valid = 5;
        s2.sale_unit_median = Some(14000.0);
        s2.sale_unit_p25 = Some(13200.0);
        s2.sale_unit_p75 = Some(15200.0);
        s2.rent_unit_median = Some(41.0);
        s2.annual_yield_pct = Some(3.51);
        s2.net_annual_yield_pct = Some(3.20);

        let mk = |date: &str, id: &str, total: f64, unit: f64| ListingRecord {
            snapshot_date: Some(date.into()),
            listing_type: "sale".into(),
            source: "xingfuli_esf".into(),
            source_listing_id: id.into(),
            title: format!("三房 {id}"),
            rooms: "3室2厅".into(),
            area_sqm: Some(100.0),
            total_price_wan: Some(total),
            unit_price_sqm: Some(unit),
            url: format!("https://m.xflapp.com/ershoufang/fz-{id}.html"),
            ..Default::default()
        };

        let listings = vec![
            mk("2026-12-01", "a1", 150.0, 15000.0),
            mk("2026-12-01", "a2", 148.0, 14800.0),
            mk("2026-12-08", "a1", 125.0, 12500.0), // cut 25w (-16.7%), bargain vs 14000 median (-10.7%)
            mk("2026-12-08", "a3", 145.0, 14500.0), // new listing; a2 removed
        ];

        let dyn_out = compute_community_dynamics(&comm, &[s1, s2], &listings, 10.0);
        assert_eq!(dyn_out.sample_confidence, SampleConfidence::High);
        assert_eq!(dyn_out.yield_driver, YieldDriver::DoublePositive);
        assert_eq!(dyn_out.new_sale_count, 1);
        assert_eq!(dyn_out.removed_sale_count, 1);
        assert_eq!(dyn_out.price_cut_count, 1);
        assert_eq!(dyn_out.price_cuts[0].days_on_market, 8);
        assert!((dyn_out.price_cuts[0].drop_pct - 16.67).abs() < 0.1);
        assert_eq!(dyn_out.bargains.len(), 1);
        assert_eq!(dyn_out.bargains[0].source_listing_id, "a1");
        assert!(dyn_out.bargains[0].discount_vs_median_pct >= 10.0);
    }

    #[test]
    fn asset_assessment_distinguishes_residential_quality_and_commercial_risks() {
        let res_comm = sample_community("residential");
        let apt_comm = sample_community("apartment");
        let mut snap = DailySnapshot::new_empty(1, "2026-12-08".into(), "2026-12-08T09:00:00".into());
        snap.sale_count_valid = 8;
        snap.rent_count_valid = 7;
        snap.sale_unit_median = Some(14000.0);
        snap.sale_unit_p25 = Some(13200.0);
        snap.sale_unit_p75 = Some(14800.0);
        snap.rent_unit_median = Some(46.0);
        snap.annual_yield_pct = Some(3.94);
        snap.net_annual_yield_pct = Some(3.65);
        snap.lj_sale_count = Some(30);
        snap.lj_deal_count = Some(12);
        snap.source_meta = json!({
            "benchmark": {
                "build_year": "2019年",
                "property_type": "普通住宅",
                "property_rights": "70年",
                "total_households": "1500户",
                "property_fee": "2.8元/㎡·月"
            }
        });

        let dyn_res = compute_community_dynamics(&res_comm, &[snap.clone()], &[], 10.0);
        let score_res = compute_asset_assessment(&res_comm, Some(&snap), &dyn_res, Some(-1.5));
        assert!(score_res.total_score >= 78.0, "expected Grade A, got {}", score_res.total_score);
        assert_eq!(score_res.grade, "A");
        assert_eq!(score_res.liquidity.months_of_inventory, Some(7.5));

        let dyn_apt = compute_community_dynamics(&apt_comm, &[snap.clone()], &[], 10.0);
        let score_apt = compute_asset_assessment(&apt_comm, Some(&snap), &dyn_apt, Some(-9.5));
        assert!(score_apt.total_score < score_res.total_score);
        assert!(score_apt.quality.risk_flags.iter().any(|f| f.contains("40年")));

        let mut res_with_note = sample_community("residential");
        res_with_note.notes = "对比旁边的公寓与商业办公楼盘".into();
        let mut snap_no_rights = snap.clone();
        snap_no_rights.source_meta = json!({ "benchmark": { "build_year": "2019年" } });
        let score_note = compute_asset_assessment(&res_with_note, Some(&snap_no_rights), &dyn_res, None);
        assert_eq!(score_note.quality.property_rights, PropertyRightsKind::Residential70);
    }
}
