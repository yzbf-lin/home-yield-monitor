import {
  fmt,
  escapeHtml,
  normalizeListingUrl,
  renderSourceBadge,
  computeLeveragePreview,
  assetGradeClass,
} from "./format.js";
import { api } from "./api.js";
import { state, getSelectedItem, $, showToast, updateGlider } from "./ui.js";

let leverageDefaults = {
  down_payment_pct: 20,
  mortgage_rate_pct: 3.05,
  loan_years: 30,
  target_net_yield_pct: 3.5,
};

let hooks = {
  onSelectCommunity: null,
  onOpenSettings: null,
  onRefreshOverview: null,
};

export async function refreshMarketInsights() {
  try {
    const data = await api("/api/insights");
    state.marketInsights = data;
    if (data && data.leverage_defaults) {
      leverageDefaults = { ...leverageDefaults, ...data.leverage_defaults };
    }
    renderMarketRadarPanel();
    renderAlertSettingsForm();
    return data;
  } catch (err) {
    console.warn("[home-viewer] refreshMarketInsights failed:", err);
    return null;
  }
}

export function renderMarketRadarPanel() {
  const pulseEl = $("radarPulseStrip");
  const bodyEl = $("radarBodyBox");
  if (!pulseEl || !bodyEl) return;

  const data = state.marketInsights;
  const briefing = data && data.live_briefing;
  if (!briefing) {
    pulseEl.innerHTML = '<span class="radar-pulse-item">正在分析全城异动与笋盘信号…</span>';
    bodyEl.innerHTML = '<div class="empty-hint">正在汇总跨日挂牌变化与低估房源…</div>';
    return;
  }

  const p = briefing.pulse || {};
  const distFilter = state.selectedDistrict || "ALL";
  const matchDist = (d) => distFilter === "ALL" || (d || "未分区") === distFilter;
  const cuts = (briefing.top_price_cuts || []).filter((x) => matchDist(x.district));
  const bargains = (briefing.top_bargains || []).filter((x) => matchDist(x.district));
  const alerts = (briefing.alerts || []).filter((x) => matchDist(x.district));

  if ($("radarBargainsCnt")) $("radarBargainsCnt").textContent = String(bargains.length);
  if ($("radarCutsCnt")) $("radarCutsCnt").textContent = String(cuts.length);
  if ($("radarAlertsCnt")) $("radarAlertsCnt").textContent = String(alerts.length);

  const totalBargainsDisplay = distFilter === "ALL" ? (p.total_bargains ?? bargains.length) : bargains.length;
  const scopePrefix = distFilter === "ALL" ? "" : `${escapeHtml(distFilter)} · `;
  pulseEl.innerHTML = `
    <span class="radar-pulse-item tabular">${scopePrefix}低估笋盘 <strong>${totalBargainsDisplay}</strong> 套</span>
    <span class="radar-pulse-item tabular">全城降价 / 涨价 <strong>${p.total_price_cuts || 0}</strong> / ${p.total_price_hikes || 0}</span>
    <span class="radar-pulse-item tabular">全城新上 / 去化 <strong>+${p.total_new_sale || 0}</strong> / -${p.total_removed_sale || 0}</span>
    <span class="radar-pulse-item tabular">A级优质资产 <strong>${p.grade_a_count || 0}</strong> 个</span>
  `;

  const tab = state.radarTab || "bargains";

  if (tab === "bargains") {
    if (!bargains.length) {
      bodyEl.innerHTML =
        '<div class="empty-hint">当前筛选范围内暂无低于小区中位达阈值的非异常低估房源（可在「设置 → 异动预警」调整折价阈值）。</div>';
      return;
    }
    bodyEl.innerHTML = `<div class="radar-list">
      ${bargains
        .slice(0, 12)
        .map((b) => {
          const url = normalizeListingUrl(b.url);
          const linkHtml = url
            ? `<a class="listing-link" href="${escapeHtml(url)}" target="_blank" rel="noopener noreferrer" title="${escapeHtml(b.title)}">${escapeHtml(b.title)}</a>`
            : `<span>${escapeHtml(b.title)}</span>`;
          const cutTag = b.price_cut_count > 0 ? `<span class="tag-pill tag-warn">已降价${b.price_cut_count}次</span>` : "";
          const newTag = b.is_new ? '<span class="tag-pill tag-ok">新上</span>' : "";
          return `<div class="radar-row">
            <div class="radar-row-main">
              <div class="radar-row-head">
                <button type="button" class="text-link radar-comm-btn" data-radar-cid="${b.community_id}">${escapeHtml(b.display_name)}</button>
                <span class="tag-pill tag-muted">${escapeHtml(b.district || "—")}</span>
                ${renderSourceBadge(b.source, true)}
                ${newTag}${cutTag}
              </div>
              <div class="radar-row-title">${linkHtml}</div>
              <div class="radar-row-sub tabular">${escapeHtml(b.rooms || "—")} · ${fmt(b.area_sqm, 1, "㎡")} · 总价 ${fmt(b.total_price_wan, 1, "万")} · 在架 ${b.days_on_market} 天</div>
            </div>
            <div class="radar-row-metrics tabular">
              <div class="radar-discount">-${fmt(b.discount_vs_median_pct, 1, "%")}</div>
              <div class="radar-price-cmp">${fmt(b.unit_price_sqm, 0)} vs 中位 ${fmt(b.community_median_unit, 0)}</div>
              <div class="radar-yield-est">单套净回报 <strong>${fmt(b.listing_net_yield_pct, 2, "%")}</strong></div>
            </div>
          </div>`;
        })
        .join("")}
    </div>`;
  } else if (tab === "cuts") {
    if (!cuts.length) {
      bodyEl.innerHTML =
        '<div class="empty-hint">暂未监测到跨日直降房源。系统会在连续多日快照中自动比对同一套房源（source_listing_id）报价，发现降价立即上榜。</div>';
      return;
    }
    bodyEl.innerHTML = `<div class="radar-list">
      ${cuts
        .slice(0, 12)
        .map((c) => {
          const url = normalizeListingUrl(c.url);
          const linkHtml = url
            ? `<a class="listing-link" href="${escapeHtml(url)}" target="_blank" rel="noopener noreferrer" title="${escapeHtml(c.title)}">${escapeHtml(c.title)}</a>`
            : `<span>${escapeHtml(c.title)}</span>`;
          const unitLbl = c.listing_type === "sale" ? "万" : "元/月";
          return `<div class="radar-row">
            <div class="radar-row-main">
              <div class="radar-row-head">
                <button type="button" class="text-link radar-comm-btn" data-radar-cid="${c.community_id}">${escapeHtml(c.display_name)}</button>
                <span class="tag-pill tag-muted">${escapeHtml(c.district || "—")}</span>
                <span class="tag-pill tag-warn">${c.listing_type === "sale" ? "二手房降价" : "租金下调"}</span>
                ${renderSourceBadge(c.source, true)}
              </div>
              <div class="radar-row-title">${linkHtml}</div>
              <div class="radar-row-sub tabular">${escapeHtml(c.rooms || "—")} · ${fmt(c.area_sqm, 1, "㎡")} · 在架 ${c.days_on_market} 天 · 累计调降 ${c.price_cut_count} 次</div>
            </div>
            <div class="radar-row-metrics tabular">
              <div class="radar-discount">-${fmt(c.drop_pct, 1, "%")} (-${fmt(c.drop_amount, 1, unitLbl)})</div>
              <div class="radar-price-cmp">${fmt(c.previous_price, 1, unitLbl)} → <strong>${fmt(c.current_price, 1, unitLbl)}</strong></div>
            </div>
          </div>`;
        })
        .join("")}
    </div>`;
  } else {
    const alertRows = alerts.length
      ? `<div class="radar-list">
          ${alerts
            .slice(0, 14)
            .map((a) => {
              const sevCls =
                a.severity === "opportunity"
                  ? "tag-ok"
                  : a.severity === "warn"
                    ? "tag-warn"
                    : "tag-muted";
              const linkPart = a.url
                ? ` <a class="listing-link" href="${escapeHtml(normalizeListingUrl(a.url))}" target="_blank" rel="noopener noreferrer">原页 ↗</a>`
                : "";
              return `<div class="radar-row radar-row-compact">
                <div class="radar-row-main">
                  <div class="radar-row-head">
                    <span class="tag-pill ${sevCls}">${escapeHtml(a.title)}</span>
                    <button type="button" class="text-link radar-comm-btn" data-radar-cid="${a.community_id}">${escapeHtml(a.display_name)}</button>
                    <span class="tag-pill tag-muted">${escapeHtml(a.district || "—")}</span>
                  </div>
                  <div class="radar-row-sub">${escapeHtml(a.detail)}${linkPart}</div>
                </div>
              </div>`;
            })
            .join("")}
        </div>`
      : '<div class="empty-hint">当前规则下暂无触发项，可在设置中调整目标净租售比、降价或笋盘折价阈值。</div>';

    const recentRuns = (data.recent_briefings || []).slice(0, 3);
    const histHtml = recentRuns.length
      ? `<div class="radar-briefing-foot">
          <span>最近推送记录：${escapeHtml(recentRuns[0].created_at || "")} · ${escapeHtml(recentRuns[0].headline || "")}</span>
        </div>`
      : "";
    bodyEl.innerHTML = alertRows + histHtml;
  }

  bodyEl.querySelectorAll("[data-radar-cid]").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (hooks.onSelectCommunity) hooks.onSelectCommunity(Number(btn.dataset.radarCid));
    });
  });
}

export function renderAssetAssessmentCard() {
  const box = $("assetAssessmentBox");
  const driverEl = $("detailDriverTag");
  if (!box) return;
  const ins = state.selectedInsights;
  if (!ins || !ins.assessment || !ins.dynamics) {
    box.innerHTML = '<div class="empty-hint">正在计算流动性与资产质地评估…</div>';
    if (driverEl) driverEl.classList.add("hidden");
    return;
  }

  const sc = ins.assessment;
  const dyn = ins.dynamics;
  const liq = sc.liquidity || {};
  const q = sc.quality || {};

  if (driverEl) {
    const chgParts = [];
    if (dyn.sale_unit_chg_pct != null) {
      chgParts.push(`售 ${dyn.sale_unit_chg_pct >= 0 ? "+" : ""}${dyn.sale_unit_chg_pct.toFixed(1)}%`);
    }
    if (dyn.rent_unit_chg_pct != null) {
      chgParts.push(`租 ${dyn.rent_unit_chg_pct >= 0 ? "+" : ""}${dyn.rent_unit_chg_pct.toFixed(1)}%`);
    }
    driverEl.textContent = chgParts.length
      ? `${dyn.yield_driver_label}（${chgParts.join(" / ")}）`
      : dyn.yield_driver_label;
    driverEl.classList.remove("hidden");
  }

  const subBar = (label, val, max) => {
    const pct = Math.min(100, Math.max(0, (Number(val || 0) / max) * 100)).toFixed(1);
    return `<div class="score-bar-item">
      <div class="score-bar-head"><span>${label}</span><strong class="tabular">${fmt(val, 1)} / ${max}</strong></div>
      <div class="score-bar-track"><div class="score-bar-fill" style="width:${pct}%"></div></div>
    </div>`;
  };

  const ageTxt = q.build_year
    ? `${q.build_year}年（约${q.building_age_years ?? "—"}年）`
    : "房龄未知";
  const moiTxt = liq.months_of_inventory != null
    ? `${fmt(liq.months_of_inventory, 1, " 个月")}${liq.deal_count_90d ? `（90天成交${liq.deal_count_90d}套）` : ""}`
    : "缺成交数据";
  const spreadTxt = liq.listing_to_deal_spread_pct != null
    ? `${liq.listing_to_deal_spread_pct >= 0 ? "+" : ""}${fmt(liq.listing_to_deal_spread_pct, 1, "%")}`
    : "—";
  const domTxt = dyn.avg_sale_dom_days != null
    ? `均 ${fmt(dyn.avg_sale_dom_days, 1, " 天")}`
    : "—";
  const dispTxt = dyn.dispersion_pct != null ? `${fmt(dyn.dispersion_pct, 1, "%")}` : "—";
  const invDeltaTxt = dyn.has_prev_snapshot
    ? `新上 +${dyn.new_sale_count} / 下架 -${dyn.removed_sale_count}`
    : "首日快照";

  const riskHtml = (q.risk_flags || []).length
    ? `<div class="risk-flag-list">${q.risk_flags
        .map((f) => `<span class="risk-flag-pill">⚠ ${escapeHtml(f)}</span>`)
        .join("")}</div>`
    : '<div class="risk-flag-ok">✓ 当前未触发高风险质地或流动性红旗</div>';

  box.innerHTML = `
    <div class="asset-score-layout">
      <div class="asset-grade-box ${assetGradeClass(sc.grade)}">
        <div class="asset-grade-letter">${escapeHtml(sc.grade)}</div>
        <div class="asset-grade-num tabular">${fmt(sc.total_score, 1)}<span>/100</span></div>
        <div class="asset-grade-conf">${escapeHtml(dyn.sample_confidence_label)}</div>
      </div>
      <div class="asset-score-bars">
        <div class="asset-score-summary">${escapeHtml(sc.summary)}</div>
        ${subBar("现金回报", sc.yield_score, 40)}
        ${subBar("流动性与透明度", sc.liquidity_score, 30)}
        ${subBar("资产质地与抗跌", sc.durability_score, 30)}
      </div>
      <div class="asset-facts-grid tabular">
        <div class="asset-fact"><span>产权 / 房龄</span><strong>${escapeHtml(q.property_rights_label)} · ${escapeHtml(ageTxt)}</strong></div>
        <div class="asset-fact"><span>去化周期</span><strong>${escapeHtml(moiTxt)}</strong></div>
        <div class="asset-fact"><span>挂牌较参考均价差</span><strong>${escapeHtml(spreadTxt)}</strong></div>
        <div class="asset-fact"><span>在售平均在架 / 离散度</span><strong>${escapeHtml(domTxt)} · ${escapeHtml(dispTxt)}</strong></div>
        <div class="asset-fact"><span>挂牌动态 / 降价</span><strong>${escapeHtml(invDeltaTxt)} · 降价 ${dyn.price_cut_count} 套</strong></div>
        <div class="asset-fact"><span>售租库存比 / 笋盘</span><strong>${dyn.sale_to_rent_ratio != null ? `${fmt(dyn.sale_to_rent_ratio, 2)}:1` : "—"} · 笋盘 ${dyn.bargains.length} 套</strong></div>
      </div>
    </div>
    ${riskHtml}
  `;
}

export function syncLeverageInputs(item) {
  const ins = state.selectedInsights;
  const lev = (ins && ins.leverage_defaults) || leverageDefaults;
  const snap = item && item.latest;
  const defaultArea =
    (snap && (snap.sale_area_median || snap.rent_area_median)) ||
    (ins && ins.leverage && ins.leverage.area_sqm) ||
    85;

  if ($("lvDownPct")) $("lvDownPct").value = String(lev.down_payment_pct ?? 20);
  if ($("lvRatePct")) $("lvRatePct").value = String(lev.mortgage_rate_pct ?? 3.05);
  if ($("lvYears")) $("lvYears").value = String(lev.loan_years ?? 30);
  if ($("lvArea")) $("lvArea").value = String(Math.round(Number(defaultArea) || 85));
  if ($("lvTargetYield")) $("lvTargetYield").value = String(lev.target_net_yield_pct ?? 3.5);
  renderLeveragePreview();
}

export function renderLeveragePreview() {
  const box = $("leverageResultsBox");
  if (!box) return;
  const item = getSelectedItem();
  const s = item && item.latest;
  if (!s || !s.rent_unit_median || !(s.sale_unit_median || s.fang_benchmark_price)) {
    box.innerHTML = '<div class="empty-hint">暂无足够挂牌单价数据以测算杠杆现金流与目标买点</div>';
    return;
  }
  const saleBasis = Number(s.sale_unit_median || s.fang_benchmark_price);
  const rentUnit = Number(s.rent_unit_median);
  const res = computeLeveragePreview(
    saleBasis,
    rentUnit,
    $("lvArea") ? $("lvArea").value : 85,
    {
      disc: $("npDiscount") ? $("npDiscount").value : 5,
      vac: $("npVacancy") ? $("npVacancy").value : 0.5,
      hold: $("npHolding") ? $("npHolding").value : 12,
      tx: $("npTxCost") ? $("npTxCost").value : 3,
    },
    {
      downPaymentPct: $("lvDownPct") ? $("lvDownPct").value : 20,
      mortgageRatePct: $("lvRatePct") ? $("lvRatePct").value : 3.05,
      loanYears: $("lvYears") ? $("lvYears").value : 30,
      targetNetYieldPct: $("lvTargetYield") ? $("lvTargetYield").value : 3.5,
    }
  );
  if (!res) return;

  const cfRounded = Math.round(res.monthlyNetCashflow);
  const cfPos = cfRounded >= 0;
  const cocPos = res.cashOnCashPct != null && Math.round(res.cashOnCashPct * 100) >= 0;
  const dscrOk = res.dscr != null && res.dscr >= 1.0;
  const gapTxt =
    res.gapToTargetPct == null
      ? "—"
      : res.gapToTargetPct <= 0
        ? `已达买点（低于目标 ${fmt(Math.abs(res.gapToTargetPct), 1, "%")}）`
        : `距买点需再降 ${fmt(res.gapToTargetPct, 1, "%")}`;

  box.innerHTML = `
    <div class="wf-card">
      <div class="wf-k">月净现金流 · DSCR 覆盖率</div>
      <div class="wf-v tabular" style="color:${cfPos ? "var(--accent)" : "var(--warn)"}">${cfRounded > 0 ? "+" : ""}${fmt(res.monthlyNetCashflow, 0, " 元/月")}</div>
      <div class="wf-sub tabular">净月租 ${fmt(res.monthlyNetRent, 0)} / 月供 ${fmt(res.monthlyMortgage, 0)} · DSCR <strong style="color:${dscrOk ? "var(--accent)" : "var(--ink)"}">${fmt(res.dscr, 2)}x</strong></div>
    </div>
    <div class="wf-card">
      <div class="wf-k">自有资金回报 (Cash-on-Cash)</div>
      <div class="wf-v tabular" style="color:${cocPos ? "var(--river)" : "var(--warn)"}">${res.cashOnCashPct != null && Math.round(res.cashOnCashPct * 100) > 0 ? "+" : ""}${fmt(res.cashOnCashPct, 2, "%")}</div>
      <div class="wf-sub tabular">实投首付+税费 ${fmt(res.cashInvestedWan, 1, "万")} · 贷款 ${fmt(res.loanAmountWan, 1, "万")}</div>
    </div>
    <div class="wf-card">
      <div class="wf-k">目标净回报买点价</div>
      <div class="wf-v tabular" style="color:var(--accent)">${fmt(res.targetBuyUnit, 0, " 元/㎡")}</div>
      <div class="wf-sub tabular">约总价 ${fmt(res.targetBuyTotalWan, 1, "万")} · ${gapTxt}</div>
    </div>
    <div class="wf-card">
      <div class="wf-k">以租养贷平衡价 (DSCR=1.0)</div>
      <div class="wf-v tabular">${fmt(res.breakevenUnit, 0, " 元/㎡")}</div>
      <div class="wf-sub tabular">约总价 ${fmt(res.breakevenTotalWan, 1, "万")} · 按 ${fmt(res.area, 0, "㎡")} 测算</div>
    </div>
  `;
}

export function renderRoomCohortHtml() {
  const ins = state.selectedInsights;
  const rows = (ins && ins.room_breakdown) || [];
  if (!rows.length) return "";
  return `<div class="bm-card bm-card-wide">
    <div class="bm-k">同小区按户型分桶租售比对照（识别高回报主力户型）</div>
    <div class="glass-table-wrap" style="margin-top:8px">
      <table class="data-table">
        <thead>
          <tr>
            <th>户型分桶</th>
            <th class="num-col">样本(售/租)</th>
            <th class="num-col">均面积</th>
            <th class="num-col">售单价中位</th>
            <th class="num-col">租单价中位</th>
            <th class="num-col">毛租售比</th>
            <th class="num-col">净租售比</th>
          </tr>
        </thead>
        <tbody>
          ${rows
            .map(
              (r) => `<tr>
            <td><strong>${escapeHtml(r.bucket)}</strong></td>
            <td class="num-col tabular">${r.sale_count} / ${r.rent_count}</td>
            <td class="num-col tabular">${fmt(r.avg_area_sqm, 1, "㎡")}</td>
            <td class="num-col tabular">${fmt(r.sale_unit_median, 0, " 元/㎡")}</td>
            <td class="num-col tabular">${fmt(r.rent_unit_median, 2, " 元/㎡·月")}</td>
            <td class="num-col tabular" style="color:var(--accent);font-weight:700">${fmt(r.gross_yield_pct, 2, "%")}</td>
            <td class="num-col tabular" style="color:var(--river);font-weight:600">${fmt(r.net_yield_pct, 2, "%")}</td>
          </tr>`
            )
            .join("")}
        </tbody>
      </table>
    </div>
  </div>`;
}

export function renderAlertSettingsForm() {
  const cfg = state.marketInsights && state.marketInsights.alert_config;
  if (!cfg) return;
  if ($("alEnabled")) $("alEnabled").checked = Boolean(cfg.enabled);
  if ($("alDesktopNotify")) $("alDesktopNotify").checked = Boolean(cfg.desktop_notify);
  if ($("alMinNetYield")) $("alMinNetYield").value = String(cfg.min_net_yield_pct ?? 3.5);
  if ($("alMinPriceDrop")) $("alMinPriceDrop").value = String(cfg.min_price_drop_pct ?? 5.0);
  if ($("alMinBargain")) $("alMinBargain").value = String(cfg.min_bargain_discount_pct ?? 10.0);
  if ($("alMaxDrawdown")) $("alMaxDrawdown").value = String(cfg.max_drawdown_30d_pct ?? 6.0);
  if ($("alInvSurge")) $("alInvSurge").value = String(cfg.inventory_surge_pct ?? 30.0);
  if ($("alMinScore")) $("alMinScore").value = String(cfg.min_asset_score ?? 75.0);
  if ($("alWebhookUrl")) $("alWebhookUrl").value = cfg.webhook_url || "";
}

async function handleSaveAlertConfig(ev) {
  ev.preventDefault();
  const btn = $("btnSaveAlertConfig");
  if (btn) btn.disabled = true;
  try {
    const payload = {
      enabled: Boolean($("alEnabled") && $("alEnabled").checked),
      desktop_notify: Boolean($("alDesktopNotify") && $("alDesktopNotify").checked),
      min_net_yield_pct: Number($("alMinNetYield").value || 3.5),
      min_price_drop_pct: Number($("alMinPriceDrop").value || 5.0),
      min_bargain_discount_pct: Number($("alMinBargain").value || 10.0),
      max_drawdown_30d_pct: Number($("alMaxDrawdown").value || 6.0),
      inventory_surge_pct: Number($("alInvSurge").value || 30.0),
      min_asset_score: Number($("alMinScore").value || 75.0),
      webhook_url: ($("alWebhookUrl").value || "").trim(),
    };
    await api("/api/alerts/config", {
      method: "POST",
      body: JSON.stringify(payload),
    });
    if (hooks.onRefreshOverview) {
      await hooks.onRefreshOverview(true);
    } else {
      await refreshMarketInsights();
    }
    showToast("已保存异动预警与推送规则");
  } catch (err) {
    showToast(`保存预警规则失败：${err.message}`);
  } finally {
    if (btn) btn.disabled = false;
  }
}

async function handleTestAlertPush() {
  const btn = $("btnTestAlertPush");
  const outEl = $("alertTestResultBox");
  if (btn) btn.disabled = true;
  if (outEl) {
    outEl.className = "cookie-result";
    outEl.textContent = "正在生成最新市场异动简报并测试推送…";
  }
  try {
    const res = await api("/api/alerts/test", { method: "POST", body: "{}" });
    const d = res.delivery || {};
    const b = res.briefing || {};
    const ok = d.ok !== false;
    if (outEl) {
      outEl.className = `cookie-result ${ok ? "is-ok" : "is-err"}`;
      outEl.textContent = `${b.headline || "简报已生成"} | 桌面通知：${d.desktop || "skipped"} | Webhook：${d.webhook || "skipped"}${d.errors && d.errors.length ? ` | ${d.errors.join("；")}` : ""}`;
    }
    await refreshMarketInsights();
    showToast(ok ? "已生成异动简报并完成测试推送" : "简报已生成，部分推送通道返回异常");
  } catch (err) {
    if (outEl) {
      outEl.className = "cookie-result is-err";
      outEl.textContent = `测试推送失败：${err.message}`;
    }
    showToast(`测试推送失败：${err.message}`);
  } finally {
    if (btn) btn.disabled = false;
  }
}

async function handleSaveLeverageDefaults() {
  try {
    const res = await api("/api/alerts/config", {
      method: "POST",
      body: JSON.stringify({
        leverage_defaults: {
          down_payment_pct: Number($("lvDownPct").value || 20),
          mortgage_rate_pct: Number($("lvRatePct").value || 3.05),
          loan_years: Number($("lvYears").value || 30),
          target_net_yield_pct: Number($("lvTargetYield").value || 3.5),
        },
      }),
    });
    if (res && res.leverage_defaults) {
      leverageDefaults = { ...leverageDefaults, ...res.leverage_defaults };
    }
    showToast("已保存为全局默认杠杆与目标买点参数");
  } catch (err) {
    showToast(`保存杠杆参数失败：${err.message}`);
  }
}

export function bindInsightsEvents({ onSelectCommunity, onOpenSettings, onRefreshOverview } = {}) {
  hooks = {
    onSelectCommunity: onSelectCommunity || null,
    onOpenSettings: onOpenSettings || null,
    onRefreshOverview: onRefreshOverview || null,
  };

  const radarTabs = $("radarTabs");
  if (radarTabs) {
    radarTabs.querySelectorAll(".seg-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        radarTabs.querySelectorAll(".seg-btn").forEach((b) => {
          const active = b === btn;
          b.classList.toggle("active", active);
          b.setAttribute("aria-selected", String(active));
        });
        state.radarTab = btn.dataset.rtab || "bargains";
        updateGlider("radarTabs");
        renderMarketRadarPanel();
      });
    });
  }

  if ($("btnRadarOpenSettings")) {
    $("btnRadarOpenSettings").addEventListener("click", () => {
      if (hooks.onOpenSettings) hooks.onOpenSettings();
    });
  }

  ["lvDownPct", "lvRatePct", "lvYears", "lvArea", "lvTargetYield"].forEach((id) => {
    if ($(id)) $(id).addEventListener("input", renderLeveragePreview);
  });
  if ($("btnSaveLeverageDefaults")) {
    $("btnSaveLeverageDefaults").addEventListener("click", handleSaveLeverageDefaults);
  }
  if ($("alertConfigForm")) {
    $("alertConfigForm").addEventListener("submit", handleSaveAlertConfig);
  }
  if ($("btnTestAlertPush")) {
    $("btnTestAlertPush").addEventListener("click", handleTestAlertPush);
  }
}
