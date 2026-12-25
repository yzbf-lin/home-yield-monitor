use crate::analytics::{
    round_digits, BargainOpportunity, CommunityDynamics, CompositeAssetScore, PriceCutEvent,
    SampleConfidence,
};
use crate::config::now_iso;
use crate::models::{Community, DailySnapshot};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_min_net_yield")]
    pub min_net_yield_pct: f64,
    #[serde(default = "default_min_price_drop")]
    pub min_price_drop_pct: f64,
    #[serde(default = "default_min_bargain_discount")]
    pub min_bargain_discount_pct: f64,
    #[serde(default = "default_max_drawdown")]
    pub max_drawdown_30d_pct: f64,
    #[serde(default = "default_inventory_surge")]
    pub inventory_surge_pct: f64,
    #[serde(default = "default_min_asset_score")]
    pub min_asset_score: f64,
    #[serde(default = "default_true")]
    pub desktop_notify: bool,
    #[serde(default)]
    pub webhook_url: String,
}

fn default_true() -> bool {
    true
}
fn default_min_net_yield() -> f64 {
    3.5
}
fn default_min_price_drop() -> f64 {
    5.0
}
fn default_min_bargain_discount() -> f64 {
    10.0
}
fn default_max_drawdown() -> f64 {
    6.0
}
fn default_inventory_surge() -> f64 {
    30.0
}
fn default_min_asset_score() -> f64 {
    75.0
}

impl Default for AlertConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            min_net_yield_pct: default_min_net_yield(),
            min_price_drop_pct: default_min_price_drop(),
            min_bargain_discount_pct: default_min_bargain_discount(),
            max_drawdown_30d_pct: default_max_drawdown(),
            inventory_surge_pct: default_inventory_surge(),
            min_asset_score: default_min_asset_score(),
            desktop_notify: true,
            webhook_url: String::new(),
        }
    }
}

impl AlertConfig {
    pub fn normalized(mut self) -> Self {
        self.min_net_yield_pct = self.min_net_yield_pct.clamp(1.0, 12.0);
        self.min_price_drop_pct = self.min_price_drop_pct.clamp(1.0, 40.0);
        self.min_bargain_discount_pct = self.min_bargain_discount_pct.clamp(4.0, 40.0);
        self.max_drawdown_30d_pct = self.max_drawdown_30d_pct.clamp(1.0, 40.0);
        self.inventory_surge_pct = self.inventory_surge_pct.clamp(10.0, 200.0);
        self.min_asset_score = self.min_asset_score.clamp(40.0, 95.0);
        self.webhook_url = self.webhook_url.trim().to_string();
        self
    }

    pub fn apply_patch(&mut self, payload: &Value) {
        if let Some(v) = payload.get("enabled").and_then(Value::as_bool) {
            self.enabled = v;
        }
        if let Some(v) = payload.get("min_net_yield_pct").and_then(Value::as_f64) {
            self.min_net_yield_pct = v;
        }
        if let Some(v) = payload.get("min_price_drop_pct").and_then(Value::as_f64) {
            self.min_price_drop_pct = v;
        }
        if let Some(v) = payload.get("min_bargain_discount_pct").and_then(Value::as_f64) {
            self.min_bargain_discount_pct = v;
        }
        if let Some(v) = payload.get("max_drawdown_30d_pct").and_then(Value::as_f64) {
            self.max_drawdown_30d_pct = v;
        }
        if let Some(v) = payload.get("inventory_surge_pct").and_then(Value::as_f64) {
            self.inventory_surge_pct = v;
        }
        if let Some(v) = payload.get("min_asset_score").and_then(Value::as_f64) {
            self.min_asset_score = v;
        }
        if let Some(v) = payload.get("desktop_notify").and_then(Value::as_bool) {
            self.desktop_notify = v;
        }
        if let Some(v) = payload.get("webhook_url").and_then(Value::as_str) {
            self.webhook_url = v.trim().to_string();
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TriggeredAlert {
    pub kind: String,
    pub severity: String,
    pub community_id: i64,
    pub display_name: String,
    pub district: String,
    pub title: String,
    pub detail: String,
    pub metric_value: Option<f64>,
    pub url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MarketPulse {
    pub total_communities: usize,
    pub valid_communities: usize,
    pub total_price_cuts: usize,
    pub total_price_hikes: usize,
    pub total_new_sale: usize,
    pub total_removed_sale: usize,
    pub total_bargains: usize,
    pub grade_a_count: usize,
    pub high_confidence_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketBriefing {
    pub briefing_date: String,
    pub created_at: String,
    pub trigger_type: String,
    pub headline: String,
    pub alert_count: usize,
    pub pulse: MarketPulse,
    pub alerts: Vec<TriggeredAlert>,
    pub top_price_cuts: Vec<PriceCutEvent>,
    pub top_bargains: Vec<BargainOpportunity>,
    pub markdown: String,
}

pub struct CommunityEvalInput<'a> {
    pub community: &'a Community,
    pub latest: Option<&'a DailySnapshot>,
    pub dynamics: &'a CommunityDynamics,
    pub score: &'a CompositeAssetScore,
}

pub fn evaluate_market_briefing(
    date: &str,
    trigger_type: &str,
    cfg: &AlertConfig,
    inputs: &[CommunityEvalInput<'_>],
) -> MarketBriefing {
    let mut alerts: Vec<TriggeredAlert> = Vec::new();
    let mut all_cuts: Vec<PriceCutEvent> = Vec::new();
    let mut all_bargains: Vec<BargainOpportunity> = Vec::new();

    let mut valid_communities = 0usize;
    let mut total_price_cuts = 0usize;
    let mut total_price_hikes = 0usize;
    let mut total_new_sale = 0usize;
    let mut total_removed_sale = 0usize;
    let mut grade_a_count = 0usize;
    let mut high_confidence_count = 0usize;

    for item in inputs {
        let c = item.community;
        let cid = c.id.unwrap_or(0);
        let dyn_m = item.dynamics;
        let sc = item.score;

        if item
            .latest
            .and_then(|s| s.annual_yield_pct)
            .is_some()
        {
            valid_communities += 1;
        }
        total_price_cuts += dyn_m.price_cut_count;
        total_price_hikes += dyn_m.price_hike_count;
        total_new_sale += dyn_m.new_sale_count;
        total_removed_sale += dyn_m.removed_sale_count;
        if sc.grade == "A" {
            grade_a_count += 1;
        }
        if dyn_m.sample_confidence == SampleConfidence::High {
            high_confidence_count += 1;
        }

        all_cuts.extend(dyn_m.price_cuts.iter().cloned());
        all_bargains.extend(dyn_m.bargains.iter().cloned());

        if !cfg.enabled {
            continue;
        }

        for cut in &dyn_m.price_cuts {
            if cut.listing_type == "sale" && cut.drop_pct >= cfg.min_price_drop_pct {
                alerts.push(TriggeredAlert {
                    kind: "listing_price_cut".to_string(),
                    severity: "opportunity".to_string(),
                    community_id: cid,
                    display_name: c.display_name.clone(),
                    district: c.district.clone(),
                    title: format!("直降 {:.1}%（-{:.1}万）", cut.drop_pct, cut.drop_amount),
                    detail: format!(
                        "{} · {:.1}万 → {:.1}万（在架 {} 天）",
                        cut.title, cut.previous_price, cut.current_price, cut.days_on_market
                    ),
                    metric_value: Some(cut.drop_pct),
                    url: cut.url.clone(),
                });
            }
        }

        for bg in dyn_m.bargains.iter().take(2) {
            if bg.discount_vs_median_pct >= cfg.min_bargain_discount_pct {
                let net_txt = bg
                    .listing_net_yield_pct
                    .map(|y| format!(" · 预估净回报 {y:.2}%"))
                    .unwrap_or_default();
                alerts.push(TriggeredAlert {
                    kind: "bargain_spotted".to_string(),
                    severity: "opportunity".to_string(),
                    community_id: cid,
                    display_name: c.display_name.clone(),
                    district: c.district.clone(),
                    title: format!("低估笋盘 -{:.1}%", bg.discount_vs_median_pct),
                    detail: format!(
                        "{} · {:.0}元/㎡（小区中位 {:.0}元/㎡）{}",
                        bg.title, bg.unit_price_sqm, bg.community_median_unit, net_txt
                    ),
                    metric_value: Some(bg.discount_vs_median_pct),
                    url: bg.url.clone(),
                });
            }
        }

        if let Some(snap) = item.latest {
            if let Some(ny) = snap.net_annual_yield_pct {
                if ny >= cfg.min_net_yield_pct && dyn_m.sample_confidence != SampleConfidence::Low {
                    alerts.push(TriggeredAlert {
                        kind: "yield_target_hit".to_string(),
                        severity: "info".to_string(),
                        community_id: cid,
                        display_name: c.display_name.clone(),
                        district: c.district.clone(),
                        title: format!("净租售比达标 {:.2}%", ny),
                        detail: format!(
                            "综合评分 {:.1} ({}级) · {} · 有效样本 售{}/租{}",
                            sc.total_score,
                            sc.grade,
                            sc.quality.property_rights_label,
                            snap.sale_count_valid,
                            snap.rent_count_valid
                        ),
                        metric_value: Some(ny),
                        url: String::new(),
                    });
                }
            }

            if sc.total_score >= cfg.min_asset_score && dyn_m.sample_confidence == SampleConfidence::High {
                alerts.push(TriggeredAlert {
                    kind: "high_score_asset".to_string(),
                    severity: "info".to_string(),
                    community_id: cid,
                    display_name: c.display_name.clone(),
                    district: c.district.clone(),
                    title: format!("优质资产 {}级（{:.1}分）", sc.grade, sc.total_score),
                    detail: format!(
                        "收益 {:.1}/40 · 流动性 {:.1}/30 · 质地 {:.1}/30",
                        sc.yield_score, sc.liquidity_score, sc.durability_score
                    ),
                    metric_value: Some(sc.total_score),
                    url: String::new(),
                });
            }

            if let Some(dd) = dyn_m.drawdown_30d_pct {
                if dd >= cfg.max_drawdown_30d_pct {
                    alerts.push(TriggeredAlert {
                        kind: "price_drawdown_30d".to_string(),
                        severity: "warn".to_string(),
                        community_id: cid,
                        display_name: c.display_name.clone(),
                        district: c.district.clone(),
                        title: format!("30日挂牌价回撤 {:.1}%", dd),
                        detail: format!(
                            "当前中位 {:.0} 元/㎡（{}）",
                            snap.sale_unit_median.unwrap_or(0.0),
                            dyn_m.yield_driver_label
                        ),
                        metric_value: Some(dd),
                        url: String::new(),
                    });
                }
            }

            if dyn_m.has_prev_snapshot && dyn_m.net_sale_delta > 0 && dyn_m.prev_sale_tracked >= 3 {
                let surge_pct = round_digits(
                    (dyn_m.net_sale_delta as f64 / dyn_m.prev_sale_tracked as f64) * 100.0,
                    1,
                );
                if surge_pct >= cfg.inventory_surge_pct {
                    alerts.push(TriggeredAlert {
                        kind: "inventory_surge".to_string(),
                        severity: "warn".to_string(),
                        community_id: cid,
                        display_name: c.display_name.clone(),
                        district: c.district.clone(),
                        title: format!("在售库存激增 +{:.0}%", surge_pct),
                        detail: format!(
                            "新上架 {} 套 / 下架 {} 套（有效在售 {} 套）",
                            dyn_m.new_sale_count, dyn_m.removed_sale_count, snap.sale_count_valid
                        ),
                        metric_value: Some(surge_pct),
                        url: String::new(),
                    });
                }
            }
        }
    }

    all_cuts.sort_by(|a, b| b.drop_pct.total_cmp(&a.drop_pct));
    all_bargains.sort_by(|a, b| {
        b.discount_vs_median_pct
            .total_cmp(&a.discount_vs_median_pct)
            .then_with(|| {
                b.listing_net_yield_pct
                    .unwrap_or(0.0)
                    .total_cmp(&a.listing_net_yield_pct.unwrap_or(0.0))
            })
    });
    alerts.sort_by(|a, b| {
        let rank = |sev: &str, kind: &str| -> u8 {
            match (sev, kind) {
                ("opportunity", "listing_price_cut") => 0,
                ("opportunity", _) => 1,
                ("warn", _) => 2,
                (_, "yield_target_hit") => 3,
                _ => 4,
            }
        };
        rank(&a.severity, &a.kind)
            .cmp(&rank(&b.severity, &b.kind))
            .then_with(|| {
                b.metric_value
                    .unwrap_or(0.0)
                    .total_cmp(&a.metric_value.unwrap_or(0.0))
            })
    });

    let pulse = MarketPulse {
        total_communities: inputs.len(),
        valid_communities,
        total_price_cuts,
        total_price_hikes,
        total_new_sale,
        total_removed_sale,
        total_bargains: all_bargains.len(),
        grade_a_count,
        high_confidence_count,
    };

    let alert_count = alerts.len();
    let headline = format!(
        "{date} 房产异动简报 · 预警 {alert_count} 条 · 降价 {total_price_cuts} 套 · 笋盘 {} 套 · A级资产 {grade_a_count} 个",
        all_bargains.len()
    );

    let top_price_cuts: Vec<PriceCutEvent> = all_cuts.into_iter().take(20).collect();
    let top_bargains: Vec<BargainOpportunity> = all_bargains.into_iter().take(24).collect();
    let capped_alerts: Vec<TriggeredAlert> = alerts.into_iter().take(40).collect();

    let markdown = format_briefing_markdown(&headline, &pulse, &capped_alerts, &top_price_cuts, &top_bargains);

    MarketBriefing {
        briefing_date: date.to_string(),
        created_at: now_iso(),
        trigger_type: trigger_type.to_string(),
        headline,
        alert_count,
        pulse,
        alerts: capped_alerts,
        top_price_cuts,
        top_bargains,
        markdown,
    }
}

pub fn format_briefing_markdown(
    headline: &str,
    pulse: &MarketPulse,
    alerts: &[TriggeredAlert],
    cuts: &[PriceCutEvent],
    bargains: &[BargainOpportunity],
) -> String {
    let mut lines = vec![
        headline.to_string(),
        format!(
            "市场脉搏：有效监控 {}/{} 项 | 降价 {} / 涨价 {} | 新上架 {} / 下架 {} | 低估笋盘 {} 套 | A级资产 {} 个",
            pulse.valid_communities,
            pulse.total_communities,
            pulse.total_price_cuts,
            pulse.total_price_hikes,
            pulse.total_new_sale,
            pulse.total_removed_sale,
            pulse.total_bargains,
            pulse.grade_a_count
        ),
    ];

    if !cuts.is_empty() {
        lines.push("\n【今日直降房源 Top 5】".to_string());
        for c in cuts.iter().take(5) {
            let price_change_str = if c.listing_type == "sale" {
                format!("{:.1}万→{:.1}万", c.previous_price, c.current_price)
            } else {
                format!("{:.0}元/月→{:.0}元/月", c.previous_price, c.current_price)
            };
            lines.push(format!(
                "- [{}] {} · {} (-{:.1}%, 在架{}天)",
                c.display_name, c.title, price_change_str, c.drop_pct, c.days_on_market
            ));
        }
    }

    if !bargains.is_empty() {
        lines.push("\n【低估笋盘雷达 Top 5】".to_string());
        for b in bargains.iter().take(5) {
            let ny = b
                .listing_net_yield_pct
                .map(|y| format!(", 净回报{y:.2}%"))
                .unwrap_or_default();
            lines.push(format!(
                "- [{}] {} · {:.0}元/㎡ (较中位-{:.1}%{})",
                b.display_name, b.title, b.unit_price_sqm, b.discount_vs_median_pct, ny
            ));
        }
    }

    if !alerts.is_empty() {
        lines.push("\n【重点规则预警】".to_string());
        for a in alerts.iter().take(6) {
            lines.push(format!("- [{} · {}] {}：{}", a.district, a.display_name, a.title, a.detail));
        }
    }

    lines.join("\n")
}

pub fn send_desktop_notification(title: &str, body: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use crate::shortcuts::{ps_single_quote, run_powershell};
        let t = ps_single_quote(title);
        let b = ps_single_quote(body);
        let script = format!(
            "$t = {t}; $b = {b}; \
             Add-Type -AssemblyName System.Windows.Forms; \
             $n = New-Object System.Windows.Forms.NotifyIcon; \
             $n.Icon = [System.Drawing.SystemIcons]::Information; \
             $n.BalloonTipTitle = $t; \
             $n.BalloonTipText = $b; \
             $n.Visible = $true; \
             $n.ShowBalloonTip(5000); \
             Start-Sleep -Milliseconds 1200; \
             $n.Dispose()"
        );
        let out = run_powershell(&script).map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("osascript")
            .args([
                "-e",
                "on run argv",
                "-e",
                "display notification (item 2 of argv) with title (item 1 of argv)",
                "-e",
                "end run",
                "--",
                title,
                body,
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (title, body);
        Ok(())
    }
}

fn host_matches_domain(host: &str, domain: &str) -> bool {
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

pub fn validate_webhook_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let url = url::Url::parse(trimmed).map_err(|_| "Webhook 地址格式无效".to_string())?;
    if !matches!(url.scheme(), "https" | "http") || !url.has_host() {
        return Err("Webhook 仅支持 HTTP/HTTPS 地址".to_string());
    }
    if let Some(host) = url.host() {
        match host {
            url::Host::Ipv4(ip) => {
                if ip.is_link_local() || ip.is_unspecified() || ip.is_broadcast() || ip.is_multicast() {
                    return Err("不允许使用链路本地或未指定网段作为 Webhook 地址".to_string());
                }
            }
            url::Host::Ipv6(ip) => {
                let seg0 = ip.segments()[0];
                let is_link_local = (seg0 & 0xffc0) == 0xfe80;
                if is_link_local || ip.is_unspecified() || ip.is_multicast() {
                    return Err("不允许使用链路本地或未指定 IPv6 作为 Webhook 地址".to_string());
                }
            }
            url::Host::Domain(domain) => {
                let dl = domain.to_ascii_lowercase();
                if dl == "metadata.google.internal" || dl.ends_with(".internal") {
                    return Err("不允许使用云元数据内部域名作为 Webhook 地址".to_string());
                }
            }
        }
    }
    Ok(url.to_string())
}

pub fn send_webhook_notification(webhook_url: &str, briefing: &MarketBriefing) -> Result<String, String> {
    let normalized = validate_webhook_url(webhook_url)?;
    if normalized.is_empty() {
        return Err("Webhook 地址为空".to_string());
    }
    let url = url::Url::parse(&normalized).map_err(|_| "Webhook 地址格式无效".to_string())?;
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    let payload = if host_matches_domain(&host, "feishu.cn")
        || host_matches_domain(&host, "larksuite.com")
    {
        json!({
            "msg_type": "text",
            "content": { "text": briefing.markdown }
        })
    } else if host_matches_domain(&host, "oapi.dingtalk.com") {
        json!({
            "msgtype": "markdown",
            "markdown": {
                "title": briefing.headline,
                "text": briefing.markdown
            }
        })
    } else if host_matches_domain(&host, "qyapi.weixin.qq.com") {
        json!({
            "msgtype": "markdown",
            "markdown": { "content": briefing.markdown }
        })
    } else {
        json!({
            "event": "home_viewer.market_briefing",
            "headline": briefing.headline,
            "date": briefing.briefing_date,
            "alert_count": briefing.alert_count,
            "pulse": briefing.pulse,
            "text": briefing.markdown,
        })
    };

    let body_json = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .post(url.as_str())
        .header("Content-Type", "application/json; charset=utf-8")
        .body(body_json)
        .send()
        .map_err(|e| format!("Webhook 请求失败：{e}"))?;
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    if status.is_success() {
        Ok(format!("HTTP {} ({})", status.as_u16(), text.chars().take(120).collect::<String>()))
    } else {
        Err(format!("Webhook 返回 HTTP {}：{}", status.as_u16(), text.chars().take(160).collect::<String>()))
    }
}

pub fn deliver_briefing(cfg: &AlertConfig, briefing: &MarketBriefing, force_desktop: bool) -> Value {
    let mut desktop_status = "skipped".to_string();
    let mut webhook_status = "skipped".to_string();
    let mut errors: Vec<String> = Vec::new();

    if cfg.desktop_notify && (force_desktop || briefing.alert_count > 0) {
        let body = format!(
            "预警 {} 条 · 降价 {} 套 · 低估笋盘 {} 套 · A级资产 {} 个",
            briefing.alert_count,
            briefing.pulse.total_price_cuts,
            briefing.pulse.total_bargains,
            briefing.pulse.grade_a_count
        );
        match send_desktop_notification("小区租售比 · 市场异动简报", &body) {
            Ok(()) => desktop_status = "ok".to_string(),
            Err(e) => {
                desktop_status = "failed".to_string();
                errors.push(format!("桌面通知失败：{e}"));
            }
        }
    }

    if !cfg.webhook_url.trim().is_empty() && (force_desktop || briefing.alert_count > 0) {
        match send_webhook_notification(&cfg.webhook_url, briefing) {
            Ok(msg) => webhook_status = format!("ok: {msg}"),
            Err(e) => {
                webhook_status = "failed".to_string();
                errors.push(e);
            }
        }
    }

    json!({
        "desktop": desktop_status,
        "webhook": webhook_status,
        "ok": errors.is_empty(),
        "errors": errors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analytics::{compute_asset_assessment, compute_community_dynamics};
    use crate::models::{default_cost_params, ListingRecord};

    #[test]
    fn briefing_evaluates_price_cut_bargain_and_yield_rules() {
        let cost = default_cost_params("residential");
        let comm = Community {
            id: Some(7),
            display_name: "融侨外滩".into(),
            province: "福建".into(),
            city: "福州".into(),
            city_code: "fz".into(),
            district: "仓山区".into(),
            search_keyword: "融侨外滩".into(),
            fang_newcode: String::new(),
            source_preference: String::new(),
            match_keywords: vec![],
            exclude_keywords: vec![],
            property_segment: "residential".into(),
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
        };
        let mut s1 = DailySnapshot::new_empty(7, "2026-12-01".into(), "2026-12-01T09:00:00".into());
        s1.sale_count_valid = 6;
        s1.rent_count_valid = 6;
        s1.sale_unit_median = Some(15000.0);
        s1.rent_unit_median = Some(48.0);
        s1.annual_yield_pct = Some(3.84);
        s1.net_annual_yield_pct = Some(3.55);

        let mut s2 = DailySnapshot::new_empty(7, "2026-12-08".into(), "2026-12-08T09:00:00".into());
        s2.sale_count_valid = 9;
        s2.rent_count_valid = 6;
        s2.sale_unit_median = Some(14000.0);
        s2.sale_unit_p25 = Some(13200.0);
        s2.sale_unit_p75 = Some(14800.0);
        s2.rent_unit_median = Some(50.0);
        s2.annual_yield_pct = Some(4.28);
        s2.net_annual_yield_pct = Some(3.95);

        let listings = vec![
            ListingRecord {
                snapshot_date: Some("2026-12-01".into()),
                listing_type: "sale".into(),
                source: "xingfuli_esf".into(),
                source_listing_id: "x1".into(),
                title: "急售三房".into(),
                area_sqm: Some(100.0),
                total_price_wan: Some(150.0),
                unit_price_sqm: Some(15000.0),
                ..Default::default()
            },
            ListingRecord {
                snapshot_date: Some("2026-12-08".into()),
                listing_type: "sale".into(),
                source: "xingfuli_esf".into(),
                source_listing_id: "x1".into(),
                title: "急售三房".into(),
                area_sqm: Some(100.0),
                total_price_wan: Some(122.0),
                unit_price_sqm: Some(12200.0),
                ..Default::default()
            },
        ];

        let cfg = AlertConfig::default();
        let dyn_m = compute_community_dynamics(&comm, &[s1, s2.clone()], &listings, cfg.min_bargain_discount_pct);
        let sc = compute_asset_assessment(&comm, Some(&s2), &dyn_m, Some(-2.0));
        let briefing = evaluate_market_briefing(
            "2026-12-08",
            "scheduled",
            &cfg,
            &[CommunityEvalInput {
                community: &comm,
                latest: Some(&s2),
                dynamics: &dyn_m,
                score: &sc,
            }],
        );
        assert!(briefing.alert_count >= 3);
        assert!(briefing.alerts.iter().any(|a| a.kind == "listing_price_cut"));
        assert!(briefing.alerts.iter().any(|a| a.kind == "bargain_spotted"));
        assert!(briefing.alerts.iter().any(|a| a.kind == "yield_target_hit"));
        assert!(briefing.markdown.contains("融侨外滩"));
    }

    #[test]
    fn webhook_validation_and_rental_markdown_units_work_safely() {
        assert_eq!(validate_webhook_url("").unwrap(), "");
        assert!(validate_webhook_url("https://open.feishu.cn/open-apis/bot/v2/hook/abc").is_ok());
        assert!(validate_webhook_url("http://127.0.0.1:8080/hook").is_ok());
        assert!(validate_webhook_url("javascript:alert(1)").is_err());
        assert!(validate_webhook_url("file:///etc/passwd").is_err());
        assert!(validate_webhook_url("http://169.254.169.254/latest/meta-data/").is_err());
        assert!(validate_webhook_url("http://0.0.0.0/hook").is_err());
        assert!(validate_webhook_url("http://metadata.google.internal/").is_err());
        assert!(host_matches_domain("open.feishu.cn", "feishu.cn"));
        assert!(!host_matches_domain("evil-feishu.cn", "feishu.cn"));

        let rent_cut = PriceCutEvent {
            community_id: 1,
            display_name: "三盛托斯卡纳".into(),
            district: "高新区".into(),
            listing_type: "rent".into(),
            source: "xingfuli".into(),
            source_label: "幸福里".into(),
            source_listing_id: "r1".into(),
            title: "精装两房整租".into(),
            rooms: "2室1厅".into(),
            area_sqm: Some(68.0),
            previous_price: 2800.0,
            current_price: 2400.0,
            drop_amount: 400.0,
            drop_pct: 14.3,
            total_drop_pct: Some(14.3),
            price_cut_count: 1,
            days_on_market: 4,
            url: String::new(),
        };
        let md = format_briefing_markdown(
            "test",
            &MarketPulse::default(),
            &[],
            &[rent_cut],
            &[],
        );
        assert!(md.contains("2800元/月→2400元/月"));
        assert!(!md.contains("2800.0万"));
    }
}
