use super::HomeViewerService;
use crate::alerts::{
    deliver_briefing, evaluate_market_briefing, AlertConfig, CommunityEvalInput, MarketBriefing,
};
use crate::analytics::{
    compute_asset_assessment, compute_community_dynamics, compute_leverage_metrics,
    compute_room_breakdown, CommunityDynamics, CompositeAssetScore, LeverageParams,
};
use crate::config::{append_log, today_str};
use crate::models::{Community, CostParams, DailySnapshot};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::HashMap;

const SETTING_ALERT_CONFIG: &str = "market_alert_config";
const SETTING_LEVERAGE_PARAMS: &str = "market_leverage_params";

pub(crate) struct EvaluatedCommunity {
    pub(crate) community: Community,
    pub(crate) latest: Option<DailySnapshot>,
    pub(crate) dynamics: CommunityDynamics,
    pub(crate) score: CompositeAssetScore,
}

impl HomeViewerService {
    pub fn load_alert_config(&self) -> AlertConfig {
        match self.db.get_setting(SETTING_ALERT_CONFIG) {
            Ok(Some(raw)) => serde_json::from_str::<AlertConfig>(&raw)
                .unwrap_or_default()
                .normalized(),
            _ => AlertConfig::default(),
        }
    }

    pub fn update_alert_config(&self, payload: &Value) -> Result<AlertConfig> {
        let mut cfg = self.load_alert_config();
        cfg.apply_patch(payload);
        let mut cfg = cfg.normalized();
        cfg.webhook_url = crate::alerts::validate_webhook_url(&cfg.webhook_url)
            .map_err(|e| anyhow!(e))?;
        self.db
            .set_setting(SETTING_ALERT_CONFIG, &serde_json::to_string(&cfg)?)?;
        Ok(cfg)
    }

    pub fn load_leverage_params(&self) -> LeverageParams {
        match self.db.get_setting(SETTING_LEVERAGE_PARAMS) {
            Ok(Some(raw)) => serde_json::from_str::<LeverageParams>(&raw).unwrap_or_default(),
            _ => LeverageParams::default(),
        }
    }

    pub fn update_leverage_params(&self, payload: &Value) -> Result<LeverageParams> {
        let mut p = self.load_leverage_params();
        if let Some(v) = payload.get("down_payment_pct").and_then(Value::as_f64) {
            p.down_payment_pct = v.clamp(10.0, 100.0);
        }
        if let Some(v) = payload.get("mortgage_rate_pct").and_then(Value::as_f64) {
            p.mortgage_rate_pct = v.clamp(0.0, 15.0);
        }
        if let Some(v) = payload.get("loan_years").and_then(Value::as_u64) {
            p.loan_years = (v as u32).clamp(1, 40);
        }
        if let Some(v) = payload.get("target_net_yield_pct").and_then(Value::as_f64) {
            p.target_net_yield_pct = v.clamp(0.5, 20.0);
        }
        self.db
            .set_setting(SETTING_LEVERAGE_PARAMS, &serde_json::to_string(&p)?)?;
        Ok(p)
    }

    pub(crate) fn district_12m_change_map(&self) -> HashMap<String, f64> {
        let mut map = HashMap::new();
        if let Ok(list) = self.db.get_market_price_history(None, 12) {
            for item in list {
                if let (Some(scope), Some(chg)) = (
                    item.get("scope_name").and_then(Value::as_str),
                    item.get("change_pct").and_then(Value::as_f64),
                ) {
                    map.insert(scope.to_string(), chg);
                }
            }
        }
        map
    }

    pub(crate) fn evaluate_all_communities(
        &self,
        alert_cfg: &AlertConfig,
        days_back: i64,
    ) -> Result<Vec<EvaluatedCommunity>> {
        let communities = self.db.list_communities(false)?;
        let recent_by_comm = self.db.get_recent_listings_all_communities(days_back)?;
        let dist_12m = self.district_12m_change_map();

        let mut evaluated = Vec::with_capacity(communities.len());
        for comm in communities {
            let cid = comm.id.unwrap_or(0);
            let history = self.db.get_snapshots_history(cid, 30)?;
            let latest = history.last().cloned();
            let recent_listings = recent_by_comm.get(&cid).map(Vec::as_slice).unwrap_or(&[]);
            let dynamics = compute_community_dynamics(
                &comm,
                &history,
                recent_listings,
                alert_cfg.min_bargain_discount_pct,
            );
            let dist_chg = dist_12m
                .get(&comm.district)
                .or_else(|| dist_12m.get("全城"))
                .copied();
            let score = compute_asset_assessment(&comm, latest.as_ref(), &dynamics, dist_chg);
            evaluated.push(EvaluatedCommunity {
                community: comm,
                latest,
                dynamics,
                score,
            });
        }
        Ok(evaluated)
    }

    pub(crate) fn build_briefing_from_evaluated(
        &self,
        trigger_type: &str,
        alert_cfg: &AlertConfig,
        evaluated: &[EvaluatedCommunity],
    ) -> MarketBriefing {
        let inputs: Vec<CommunityEvalInput<'_>> = evaluated
            .iter()
            .map(|e| CommunityEvalInput {
                community: &e.community,
                latest: e.latest.as_ref(),
                dynamics: &e.dynamics,
                score: &e.score,
            })
            .collect();
        evaluate_market_briefing(&today_str(), trigger_type, alert_cfg, &inputs)
    }

    pub fn evaluate_and_record_briefing(
        &self,
        trigger_type: &str,
        deliver: bool,
        force_desktop: bool,
    ) -> Result<(MarketBriefing, Value)> {
        let cfg = self.load_alert_config();
        let evaluated = self.evaluate_all_communities(&cfg, 30)?;
        let briefing = self.build_briefing_from_evaluated(trigger_type, &cfg, &evaluated);
        let delivery = if deliver && cfg.enabled {
            deliver_briefing(&cfg, &briefing, force_desktop)
        } else {
            json!({ "desktop": "skipped", "webhook": "skipped", "ok": true, "errors": [] })
        };
        let summary_val = serde_json::to_value(&briefing)?;
        let _ = self.db.save_market_briefing(&crate::db::BriefingInsert {
            briefing_date: &briefing.briefing_date,
            created_at: &briefing.created_at,
            trigger_type,
            headline: &briefing.headline,
            alert_count: briefing.alert_count,
            summary: &summary_val,
            delivery: &delivery,
        });
        if deliver {
            append_log(
                &self.paths.daily_log_path(),
                "INFO",
                &format!(
                    "[Briefing] {} | delivery={}",
                    briefing.headline,
                    delivery
                ),
            );
        }
        Ok((briefing, delivery))
    }

    pub fn get_market_insights(&self) -> Result<Value> {
        let cfg = self.load_alert_config();
        let leverage_defaults = self.load_leverage_params();
        let evaluated = self.evaluate_all_communities(&cfg, 30)?;
        let live_briefing = self.build_briefing_from_evaluated("live", &cfg, &evaluated);
        let recent_briefings = self.db.list_market_briefings(10)?;

        let mut ranked_assets: Vec<Value> = evaluated
            .iter()
            .filter(|e| e.latest.as_ref().and_then(|s| s.annual_yield_pct).is_some())
            .map(|e| {
                let c = &e.community;
                let s = e.latest.as_ref();
                json!({
                    "community_id": c.id,
                    "display_name": c.display_name,
                    "district": c.district,
                    "total_score": e.score.total_score,
                    "grade": e.score.grade,
                    "yield_score": e.score.yield_score,
                    "liquidity_score": e.score.liquidity_score,
                    "durability_score": e.score.durability_score,
                    "net_annual_yield_pct": s.and_then(|x| x.net_annual_yield_pct),
                    "annual_yield_pct": s.and_then(|x| x.annual_yield_pct),
                    "sample_confidence": e.dynamics.sample_confidence,
                    "sample_confidence_label": e.dynamics.sample_confidence_label,
                    "property_rights_label": e.score.quality.property_rights_label,
                    "months_of_inventory": e.score.liquidity.months_of_inventory,
                    "risk_flags": e.score.quality.risk_flags,
                })
            })
            .collect();
        ranked_assets.sort_by(|a, b| {
            let sa = a.get("total_score").and_then(Value::as_f64).unwrap_or(0.0);
            let sb = b.get("total_score").and_then(Value::as_f64).unwrap_or(0.0);
            sb.total_cmp(&sa)
        });
        ranked_assets.truncate(12);

        Ok(json!({
            "alert_config": cfg,
            "leverage_defaults": leverage_defaults,
            "live_briefing": live_briefing,
            "top_assets": ranked_assets,
            "recent_briefings": recent_briefings,
        }))
    }

    pub fn get_community_insights(&self, community_id: i64) -> Result<Value> {
        let Some(comm) = self.db.get_community(community_id)? else {
            return Err(anyhow!("小区不存在"));
        };
        let cfg = self.load_alert_config();
        let lev = self.load_leverage_params();
        let history = self.db.get_snapshots_history(community_id, 60)?;
        let latest = history.last();
        let recent_listings = self.db.get_recent_listings_for_community(community_id, 30)?;
        let latest_listings = self
            .db
            .get_listings_for_snapshot(community_id, None, None, false)?;

        let dynamics = compute_community_dynamics(
            &comm,
            &history,
            &recent_listings,
            cfg.min_bargain_discount_pct,
        );
        let dist_12m = self.district_12m_change_map();
        let dist_chg = dist_12m
            .get(&comm.district)
            .or_else(|| dist_12m.get("全城"))
            .copied();
        let assessment = compute_asset_assessment(&comm, latest, &dynamics, dist_chg);
        let room_breakdown = compute_room_breakdown(&comm, &latest_listings);

        let default_area = latest
            .and_then(|s| s.sale_area_median.or(s.rent_area_median))
            .unwrap_or(85.0);
        let sale_basis = latest.and_then(|s| s.sale_unit_median.or(s.fang_benchmark_price));
        let rent_basis = latest.and_then(|s| s.rent_unit_median);
        let cost = CostParams {
            sale_discount_pct: comm.sale_discount_pct,
            vacancy_months: comm.vacancy_months,
            annual_holding_cost_sqm: comm.annual_holding_cost_sqm,
            tx_cost_pct: comm.tx_cost_pct,
        };
        let leverage = compute_leverage_metrics(sale_basis, rent_basis, default_area, cost, lev);

        Ok(json!({
            "community_id": community_id,
            "dynamics": dynamics,
            "assessment": assessment,
            "room_breakdown": room_breakdown,
            "leverage_defaults": lev,
            "leverage": leverage,
        }))
    }
}
