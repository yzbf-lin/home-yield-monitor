import {
  fmt,
  percentile,
  escapeHtml,
  canonicalSourceId,
  snapshotSummary,
  renderSourceBadge,
  computeNetYieldPreview,
  scopeColor,
  buildDailyMacroSeries,
} from "./format.js";
import { state, getSelectedItem, $ } from "./ui.js";

export function renderSparklineSvg(points) {
  const vals = (points || [])
    .map((p) => p.annual_yield_pct)
    .filter((v) => v !== null && v !== undefined);
  if (vals.length < 2) {
    return '<svg class="watch-spark" viewBox="0 0 68 20"></svg>';
  }
  const min = Math.min(...vals);
  const max = Math.max(...vals);
  const span = max - min || 0.2;
  const coords = vals.map((v, i) => {
    const x = 2 + (i / (vals.length - 1)) * 64;
    const y = 17 - ((v - min) / span) * 14;
    return `${x.toFixed(1)},${y.toFixed(1)}`;
  });
  return `<svg class="watch-spark" viewBox="0 0 68 20" aria-hidden="true">
    <polyline fill="none" stroke="var(--accent)" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" points="${coords.join(" ")}" />
  </svg>`;
}

export function buildMarketPriceSvg(seriesToPlot, W = 540, H = 208) {
  if (!seriesToPlot.length) {
    return '<div class="empty-hint">暂无官方 12 个月历史房价数据，点击「刷新月度历史」立即拉取。</div>';
  }
  const monthsSet = new Set();
  const allPrices = [];
  seriesToPlot.forEach((s) => {
    (s.points || []).forEach((p) => {
      monthsSet.add(p.month);
      if (p.price > 0) allPrices.push(Number(p.price));
    });
  });
  const months = Array.from(monthsSet).sort();
  if (!months.length || !allPrices.length) {
    return '<div class="empty-hint">暂无有效月度价格点</div>';
  }
  const pad = { top: 18, right: 20, bottom: 28, left: 54 };
  const cw = W - pad.left - pad.right;
  const ch = H - pad.top - pad.bottom;
  const rawMin = Math.min(...allPrices);
  const rawMax = Math.max(...allPrices);
  const padVal = Math.max(400, (rawMax - rawMin) * 0.14);
  const minY = Math.max(0, Math.floor((rawMin - padVal) / 500) * 500);
  const maxY = Math.ceil((rawMax + padVal) / 500) * 500;
  const spanY = Math.max(1000, maxY - minY);
  const xAt = (i) => (months.length <= 1 ? pad.left + cw / 2 : pad.left + (i / (months.length - 1)) * cw);
  const yAt = (v) => pad.top + ch - ((v - minY) / spanY) * ch;

  const gridLines = [];
  for (let i = 0; i <= 4; i++) {
    const v = minY + (spanY * i) / 4;
    const y = yAt(v);
    gridLines.push(
      `<line x1="${pad.left}" y1="${y.toFixed(1)}" x2="${W - pad.right}" y2="${y.toFixed(1)}" stroke="var(--chart-grid)" stroke-width="1" />` +
        `<text x="${pad.left - 8}" y="${(y + 3.5).toFixed(1)}" text-anchor="end" fill="var(--ink-muted)" font-size="10">${Math.round(v).toLocaleString("zh-CN")}</text>`
    );
  }

  const xLabels = months
    .map((m, i) => ({ m, i }))
    .filter((o) => o.i % 2 === 0 || o.i === months.length - 1)
    .map(
      (o) =>
        `<text x="${xAt(o.i).toFixed(1)}" y="${H - 7}" text-anchor="middle" fill="var(--ink-muted)" font-size="10">${o.m.slice(2)}</text>`
    );

  let dealBars = "";
  if (seriesToPlot.length === 1) {
    const pts = seriesToPlot[0].points || [];
    const maxDeals = Math.max(0, ...pts.map((p) => Number(p.deals || 0)));
    if (maxDeals > 0) {
      const bw = Math.max(8, Math.min(20, cw / Math.max(12, months.length * 1.8)));
      dealBars = pts
        .map((p) => {
          const mi = months.indexOf(p.month);
          const d = Number(p.deals || 0);
          if (mi < 0 || d <= 0) return "";
          const bh = (d / maxDeals) * (ch * 0.28);
          const x = xAt(mi) - bw / 2;
          const y = pad.top + ch - bh;
          return `<rect x="${x.toFixed(1)}" y="${y.toFixed(1)}" width="${bw.toFixed(1)}" height="${bh.toFixed(1)}" rx="3" fill="var(--river)" fill-opacity="0.18" />`;
        })
        .join("");
    }
  }

  const linesAndDots = seriesToPlot
    .map((s, sIdx) => {
      const col = scopeColor(s.scope_name, sIdx);
      const isCity = s.scope_name === "全城" && seriesToPlot.length > 1;
      const pts = (s.points || [])
        .map((p) => {
          const mi = months.indexOf(p.month);
          return mi >= 0 ? { x: xAt(mi), y: yAt(p.price), p } : null;
        })
        .filter(Boolean);
      if (!pts.length) return "";
      const poly = pts.map((o) => `${o.x.toFixed(1)},${o.y.toFixed(1)}`).join(" ");
      const area =
        seriesToPlot.length === 1 && pts.length >= 2
          ? `<path d="M ${pts[0].x.toFixed(1)},${pad.top + ch} L ${poly} L ${pts[pts.length - 1].x.toFixed(1)},${pad.top + ch} Z" fill="${col}" fill-opacity="0.13" />`
          : "";
      const dots = pts
        .map(
          (o) =>
            `<circle class="mhist-dot" data-scope="${escapeHtml(s.scope_name)}" data-month="${escapeHtml(o.p.month)}" data-price="${o.p.price}" data-deals="${o.p.deals || ""}" cx="${o.x.toFixed(1)}" cy="${o.y.toFixed(1)}" r="${seriesToPlot.length === 1 ? 3.8 : 2.8}" fill="${col}" stroke="var(--dot-stroke)" stroke-width="1.4" style="cursor:pointer" />`
        )
        .join("");
      return `${area}<polyline fill="none" stroke="${col}" stroke-width="${isCity ? 1.8 : 2.2}" ${isCity ? 'stroke-dasharray="4 3"' : ""} stroke-linecap="round" stroke-linejoin="round" points="${poly}" />${dots}`;
    })
    .join("");

  return `<svg viewBox="0 0 ${W} ${H}" style="width:100%;height:auto;display:block">
    ${gridLines.join("")}
    ${dealBars}
    ${linesAndDots}
    ${xLabels.join("")}
  </svg><div class="chart-tooltip hidden"></div>`;
}

export function bindMarketHistoryTooltips(containerEl) {
  if (!containerEl) return;
  const tip = containerEl.querySelector(".chart-tooltip");
  if (!tip) return;
  containerEl.querySelectorAll(".mhist-dot").forEach((dot) => {
    dot.addEventListener("mouseenter", (ev) => {
      const sc = dot.dataset.scope;
      const mo = dot.dataset.month;
      const pr = Number(dot.dataset.price);
      const dl = dot.dataset.deals ? `<br/>参考成交/挂牌量：${dot.dataset.deals} 套` : "";
      tip.innerHTML = `<strong>${escapeHtml(sc)} · ${escapeHtml(mo)}</strong><br/>官方月均价：${fmt(pr, 0, " 元/㎡")}${dl}`;
      tip.classList.remove("hidden");
      const rect = containerEl.getBoundingClientRect();
      tip.style.left = `${Math.min(rect.width - 190, Math.max(8, ev.clientX - rect.left + 12))}px`;
      tip.style.top = `${Math.max(4, ev.clientY - rect.top - 52)}px`;
    });
    dot.addEventListener("mouseleave", () => tip.classList.add("hidden"));
  });
}

export function renderDistrictDispersionBox(summary, { onJumpDistrict } = {}) {
  const box = $("districtDispersionBox");
  if (!box) return;
  if (!summary || !summary.length) {
    box.innerHTML = '<div class="empty-hint">暂无区域汇总数据</div>';
    return;
  }

  const items = (state.overview && state.overview.items) || [];
  const distRows = summary.map((d) => {
    const itemsInD = items.filter(
      (it) => (it.community.district || "未分区") === d.district && it.latest && it.latest.annual_yield_pct != null
    );
    const ys = itemsInD.map((it) => Number(it.latest.annual_yield_pct)).sort((a, b) => a - b);
    return {
      district: d.district,
      gross: Number(d.median_gross_yield_pct || 0),
      net: Number(d.median_net_yield_pct || 0),
      min: ys.length ? ys[0] : 0,
      p25: percentile(ys, 0.25) || 0,
      p75: percentile(ys, 0.75) || 0,
      max: ys.length ? ys[ys.length - 1] : 0,
      n: ys.length,
    };
  });

  const W = 820;
  const rowH = 38;
  const pad = { top: 20, right: 112, bottom: 26, left: 86 };
  const H = pad.top + pad.bottom + Math.max(1, distRows.length) * rowH;
  const cw = W - pad.left - pad.right;
  const maxX = Math.max(5.5, Math.ceil(Math.max(...distRows.map((r) => r.max), 4.5)));
  const xOf = (v) => pad.left + (Math.max(0, Math.min(maxX, v)) / maxX) * cw;

  const ticks = [0, 1, 2, 3.1, 4, 5, 6].filter((t) => t <= maxX);
  const vGrid = ticks
    .map((t) => {
      const x = xOf(t);
      const isRef = t === 2 || t === 3.1 || t === 4;
      return `<line x1="${x.toFixed(1)}" y1="${pad.top - 4}" x2="${x.toFixed(1)}" y2="${H - pad.bottom}" stroke="${isRef ? "var(--ink-muted)" : "var(--chart-grid)"}" stroke-opacity="${isRef ? "0.42" : "1"}" ${isRef ? 'stroke-dasharray="3 3"' : ""} stroke-width="1" />
        <text x="${x.toFixed(1)}" y="${H - 8}" text-anchor="middle" fill="var(--ink-muted)" font-size="10.5">${t}%</text>`;
    })
    .join("");

  const rowsSvg = distRows
    .map((r, idx) => {
      const cy = pad.top + idx * rowH + rowH / 2;
      return `<g data-jump-dist="${escapeHtml(r.district)}" style="cursor:pointer">
        <title>点击按 ${escapeHtml(r.district)} 筛选</title>
        <rect x="0" y="${(cy - rowH / 2).toFixed(1)}" width="${W}" height="${rowH}" fill="transparent" />
        <text x="${pad.left - 10}" y="${(cy + 4).toFixed(1)}" text-anchor="end" fill="var(--ink)" font-size="12" font-weight="600">${escapeHtml(r.district)}</text>
        <line x1="${xOf(r.min).toFixed(1)}" y1="${cy}" x2="${xOf(r.max).toFixed(1)}" y2="${cy}" stroke="var(--ink-muted)" stroke-opacity="0.45" stroke-width="2" />
        <rect x="${xOf(r.p25).toFixed(1)}" y="${(cy - 6).toFixed(1)}" width="${Math.max(4, xOf(r.p75) - xOf(r.p25)).toFixed(1)}" height="12" rx="6" fill="var(--accent)" fill-opacity="0.24" stroke="var(--accent)" stroke-opacity="0.65" stroke-width="1" />
        <circle cx="${xOf(r.net).toFixed(1)}" cy="${cy}" r="4.2" fill="var(--river)" stroke="var(--dot-stroke)" stroke-width="1.5" />
        <circle cx="${xOf(r.gross).toFixed(1)}" cy="${cy}" r="5.2" fill="var(--accent)" stroke="var(--dot-stroke)" stroke-width="1.8" />
        <text x="${W - pad.right + 10}" y="${(cy + 4).toFixed(1)}" fill="var(--accent)" font-size="11.5" font-weight="700">${fmt(r.gross, 2, "%")} <tspan fill="var(--ink-muted)" font-weight="500">(${r.n}项)</tspan></text>
      </g>`;
    })
    .join("");

  box.innerHTML = `<svg viewBox="0 0 ${W} ${H}" style="width:100%;height:auto;display:block">
    ${vGrid}
    ${rowsSvg}
  </svg>`;

  if (onJumpDistrict) {
    box.querySelectorAll("[data-jump-dist]").forEach((el) => {
      el.addEventListener("click", () => onJumpDistrict(el.dataset.jumpDist));
    });
  }
}

export function renderMacroTrendPanel(scopedItems, summary) {
  const box = $("macroChartBox");
  if (!box) return;
  const scopeLabel =
    state.selectedDistrict === "ALL"
      ? `全城 ${scopedItems.length} 项`
      : `${state.selectedDistrict} ${scopedItems.length} 项`;
  if ($("macroScopeTag")) $("macroScopeTag").textContent = scopeLabel;

  const validItems = scopedItems.filter((x) => x.latest && x.latest.annual_yield_pct != null);
  const series = buildDailyMacroSeries(scopedItems);
  const tab = state.macroTab;

  if (tab === "yield_trend") {
    if ($("macroTrendTitle")) {
      $("macroTrendTitle").textContent =
        state.selectedDistrict === "ALL" ? "全城租售比走势与收益结构" : `${state.selectedDistrict} 租售比走势与收益结构`;
    }
    if ($("macroTrendDesc")) {
      $("macroTrendDesc").textContent =
        series.length >= 2
          ? `已沉淀 ${series.length} 日连续中位轨迹，对照 10 年国债 2.0% / 商贷 3.1% / 均衡线 4.0%`
          : "左图展示每日毛/净租售比基准与趋势线，右图实时刻画当前楼盘租售比收益区间分布";
    }

    const W = 540;
    const H = 208;
    const pad = { top: 20, right: 20, bottom: 30, left: 46 };
    const cw = W - pad.left - pad.right;
    const ch = H - pad.top - pad.bottom;

    const allY = [1.2, 4.3];
    series.forEach((p) => {
      if (p.gross != null) allY.push(p.gross);
      if (p.net != null) allY.push(p.net);
    });
    const minY = Math.max(0, Math.floor((Math.min(...allY) - 0.25) * 2) / 2);
    const maxY = Math.ceil((Math.max(...allY) + 0.3) * 2) / 2;
    const spanY = Math.max(0.8, maxY - minY);
    const yAt = (v) => pad.top + ch - ((v - minY) / spanY) * ch;

    const refs = [
      { val: 2.0, label: "国债 2.0%" },
      { val: 3.1, label: "商贷 3.1%" },
      { val: 4.0, label: "均衡 4.0%" },
    ].filter((r) => r.val >= minY && r.val <= maxY);

    const gridLines = [];
    for (let i = 0; i <= 4; i++) {
      const v = minY + (spanY * i) / 4;
      const y = yAt(v);
      gridLines.push(
        `<line x1="${pad.left}" y1="${y.toFixed(1)}" x2="${W - pad.right}" y2="${y.toFixed(1)}" stroke="var(--chart-grid)" stroke-width="1" />` +
          `<text x="${pad.left - 8}" y="${(y + 3.5).toFixed(1)}" text-anchor="end" fill="var(--ink-muted)" font-size="10.5">${v.toFixed(1)}%</text>`
      );
    }
    const refLines = refs.map((r) => {
      const y = yAt(r.val);
      return (
        `<line x1="${pad.left}" y1="${y.toFixed(1)}" x2="${W - pad.right}" y2="${y.toFixed(1)}" stroke="var(--ink-muted)" stroke-opacity="0.38" stroke-dasharray="3 3" stroke-width="1" />` +
        `<text x="${W - pad.right - 2}" y="${(y - 4).toFixed(1)}" text-anchor="end" fill="var(--ink-muted)" font-size="9.5">${r.label}</text>`
      );
    });

    const xAt = (i) =>
      series.length <= 1 ? pad.left + cw * 0.5 : pad.left + (i / (series.length - 1)) * cw;

    const grossPts = series.map((p, i) => ({ x: xAt(i), y: yAt(p.gross || 0), p })).filter((o) => o.p.gross != null);
    const netPts = series.map((p, i) => ({ x: xAt(i), y: yAt(p.net || 0), p })).filter((o) => o.p.net != null);

    const gPoly = grossPts.map((o) => `${o.x.toFixed(1)},${o.y.toFixed(1)}`).join(" ");
    const nPoly = netPts.map((o) => `${o.x.toFixed(1)},${o.y.toFixed(1)}`).join(" ");
    const gArea =
      grossPts.length >= 2
        ? `M ${grossPts[0].x.toFixed(1)},${pad.top + ch} L ${gPoly} L ${grossPts[grossPts.length - 1].x.toFixed(1)},${pad.top + ch} Z`
        : "";

    const step = Math.max(1, Math.ceil(series.length / 6));
    const xLabels = series
      .map((p, i) => ({ x: xAt(i), p, i }))
      .filter((o) => o.i % step === 0 || o.i === series.length - 1)
      .map(
        (o) =>
          `<text x="${o.x.toFixed(1)}" y="${H - 7}" text-anchor="middle" fill="var(--ink-muted)" font-size="10.5">${o.p.date.slice(5)}</text>`
      );

    let anchorCallout = "";
    if (series.length === 1 && grossPts[0] && netPts[0]) {
      const gp = grossPts[0];
      const np = netPts[0];
      anchorCallout = `
        <line x1="${gp.x.toFixed(1)}" y1="${gp.y.toFixed(1)}" x2="${np.x.toFixed(1)}" y2="${np.y.toFixed(1)}" stroke="var(--accent)" stroke-opacity="0.45" stroke-width="2" />
        <text x="${(gp.x + 14).toFixed(1)}" y="${(gp.y - 3).toFixed(1)}" fill="var(--accent)" font-size="11.5" font-weight="700">毛中位 ${fmt(gp.p.gross, 2, "%")}</text>
        <text x="${(np.x + 14).toFixed(1)}" y="${(np.y + 13).toFixed(1)}" fill="var(--river)" font-size="11" font-weight="600">净中位 ${fmt(np.p.net, 2, "%")}</text>
      `;
    }

    const dotsHtml = grossPts
      .map((o, idx) => {
        const np = netPts[idx];
        return `<g class="macro-pt" data-midx="${idx}" style="cursor:pointer">
          <circle cx="${o.x.toFixed(1)}" cy="${o.y.toFixed(1)}" r="${series.length === 1 ? 10 : 6.5}" fill="var(--accent)" fill-opacity="0.18" />
          <circle cx="${o.x.toFixed(1)}" cy="${o.y.toFixed(1)}" r="${series.length === 1 ? 5 : 3.6}" fill="var(--accent)" stroke="var(--dot-stroke)" stroke-width="1.8" />
          ${np ? `<circle cx="${np.x.toFixed(1)}" cy="${np.y.toFixed(1)}" r="${series.length === 1 ? 4.4 : 3.1}" fill="var(--river)" stroke="var(--dot-stroke)" stroke-width="1.6" />` : ""}
        </g>`;
      })
      .join("");

    const trendSvg = `<svg viewBox="0 0 ${W} ${H}" style="width:100%;height:auto;display:block">
      <defs>
        <linearGradient id="macroGrossGrad" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" style="stop-color:var(--accent);stop-opacity:0.24" />
          <stop offset="100%" style="stop-color:var(--accent);stop-opacity:0.01" />
        </linearGradient>
      </defs>
      ${gridLines.join("")}
      ${refLines.join("")}
      ${gArea ? `<path d="${gArea}" fill="url(#macroGrossGrad)" />` : ""}
      ${grossPts.length >= 2 ? `<polyline class="trend-line-draw" fill="none" stroke="var(--accent)" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round" points="${gPoly}" />` : ""}
      ${netPts.length >= 2 ? `<polyline fill="none" stroke="var(--river)" stroke-width="1.9" stroke-dasharray="4 2.5" stroke-linecap="round" stroke-linejoin="round" points="${nPoly}" />` : ""}
      ${dotsHtml}
      ${anchorCallout}
      ${xLabels.join("")}
    </svg><div class="chart-tooltip hidden" id="macroTooltip"></div>`;

    const yields = validItems.map((x) => Number(x.latest.annual_yield_pct)).sort((a, b) => a - b);
    const buckets = [
      { label: "≥ 4.0% 优良", test: (v) => v >= 4.0, mid: false },
      { label: "3.1~4.0%", test: (v) => v >= 3.1 && v < 4.0, mid: false },
      { label: "2.5~3.1%", test: (v) => v >= 2.5 && v < 3.1, mid: true },
      { label: "2.0~2.5%", test: (v) => v >= 2.0 && v < 2.5, mid: true },
      { label: "< 2.0% 偏低", test: (v) => v < 2.0, mid: true },
    ];
    const bCounts = buckets.map((b) => ({ ...b, n: yields.filter(b.test).length }));
    const maxBucket = Math.max(1, ...bCounts.map((b) => b.n));
    const p25 = percentile(yields, 0.25);
    const p50 = percentile(yields, 0.5);
    const p75 = percentile(yields, 0.75);
    const pMax = yields.length ? yields[yields.length - 1] : null;

    box.innerHTML = `<div class="macro-dual-grid">
      <div class="macro-chart-card glass-inset">
        <div class="macro-card-kicker">
          <span>每日毛 / 净租售比走势 <span class="ruler-legend"><i class="leg-gross"></i>毛中位 <i class="leg-net"></i>净中位</span></span>
          <span class="macro-card-sub">${series.length >= 2 ? `${series.length} 日连续快照` : "首日基准锚点 · 次日起自动延展曲线"}</span>
        </div>
        <div class="macro-svg-wrap" id="macroTrendSvgWrap">${trendSvg}</div>
      </div>
      <div class="macro-chart-card glass-inset">
        <div class="macro-card-kicker">
          <span>毛租售比收益区间分布</span>
          <span class="macro-card-sub">有效 ${yields.length} 项</span>
        </div>
        <div class="dist-hist-grid">
          ${bCounts
            .map((b) => {
              const w = ((b.n / maxBucket) * 100).toFixed(1);
              return `<div class="hist-row">
                <span class="hist-label">${b.label}</span>
                <div class="hist-track"><div class="hist-fill ${b.mid ? "hist-mid" : ""}" style="width:${w}%"></div></div>
                <span class="hist-cnt tabular">${b.n} 项</span>
              </div>`;
            })
            .join("")}
        </div>
        <div class="quantile-strip tabular">
          <div class="q-cell"><span class="q-k">P25</span><span class="q-v">${fmt(p25, 2, "%")}</span></div>
          <div class="q-cell"><span class="q-k">中位 P50</span><span class="q-v" style="color:var(--accent)">${fmt(p50, 2, "%")}</span></div>
          <div class="q-cell"><span class="q-k">P75</span><span class="q-v">${fmt(p75, 2, "%")}</span></div>
          <div class="q-cell"><span class="q-k">最高</span><span class="q-v" style="color:var(--river)">${fmt(pMax, 2, "%")}</span></div>
        </div>
      </div>
    </div>`;

    const tip = $("macroTooltip");
    const wrap = $("macroTrendSvgWrap");
    if (tip && wrap) {
      wrap.querySelectorAll(".macro-pt").forEach((el) => {
        el.addEventListener("mouseenter", (ev) => {
          const p = series[Number(el.dataset.midx)];
          if (!p) return;
          tip.innerHTML = `<strong>${p.date}</strong><br/>毛租售比中位：${fmt(p.gross, 2, "%")}<br/>净租售比中位：${fmt(p.net, 2, "%")}<br/>有效样本：${p.count} 项`;
          tip.classList.remove("hidden");
          const rect = wrap.getBoundingClientRect();
          tip.style.left = `${Math.min(rect.width - 185, Math.max(8, ev.clientX - rect.left + 12))}px`;
          tip.style.top = `${Math.max(4, ev.clientY - rect.top - 52)}px`;
        });
        el.addEventListener("mouseleave", () => tip.classList.add("hidden"));
      });
    }
    return;
  }

  if (tab !== "price_trend") return;

  if ($("macroTrendTitle")) $("macroTrendTitle").textContent = "售租单价结构与每日走势";
  if ($("macroTrendDesc")) {
    $("macroTrendDesc").textContent = "左图呈现各区域二手房挂牌单价中位（元/㎡），右图呈现整租单价中位（元/㎡·月）";
  }

  const maxSale = Math.max(15000, ...summary.map((d) => Number(d.median_sale_unit || 0)));
  const maxRent = Math.max(40, ...summary.map((d) => Number(d.median_rent_unit || 0)));
  const latestPt = series[series.length - 1];

  box.innerHTML = `<div class="macro-dual-grid">
    <div class="macro-chart-card glass-inset">
      <div class="macro-card-kicker">
        <span>各区域二手房单价中位（元/㎡）</span>
        <span class="macro-card-sub">全城中位 ${fmt(latestPt && latestPt.sale, 0, " 元/㎡")}</span>
      </div>
      <div class="dist-hist-grid">
        ${summary
          .map((d) => {
            const v = Number(d.median_sale_unit || 0);
            const w = ((v / maxSale) * 100).toFixed(1);
            return `<div class="hist-row">
              <span class="hist-label">${escapeHtml(d.district)}</span>
              <div class="hist-track"><div class="hist-fill" style="width:${w}%"></div></div>
              <span class="hist-cnt tabular">${fmt(v, 0)}</span>
            </div>`;
          })
          .join("")}
      </div>
    </div>
    <div class="macro-chart-card glass-inset">
      <div class="macro-card-kicker">
        <span>各区域整租单价中位（元/㎡·月）</span>
        <span class="macro-card-sub">全城中位 ${fmt(latestPt && latestPt.rent, 2, " 元/㎡·月")}</span>
      </div>
      <div class="dist-hist-grid">
        ${summary
          .map((d) => {
            const v = Number(d.median_rent_unit || 0);
            const w = ((v / maxRent) * 100).toFixed(1);
            return `<div class="hist-row">
              <span class="hist-label">${escapeHtml(d.district)}</span>
              <div class="hist-track"><div class="hist-fill hist-mid" style="width:${w}%"></div></div>
              <span class="hist-cnt tabular">${fmt(v, 2)}</span>
            </div>`;
          })
          .join("")}
      </div>
    </div>
  </div>`;
}

export function renderRuler(grossYield, netYield, ratioN) {
  const pin = $("rulerPin");
  const pinLbl = $("rulerPinLabel");
  const netPin = $("rulerNetPin");
  const netLbl = $("rulerNetPinLabel");
  const glow = $("rulerFillGlow");
  const verdict = $("rulerVerdict");

  if (grossYield === null || grossYield === undefined) {
    pin.classList.add("hidden");
    netPin.classList.add("hidden");
    if (glow) glow.style.width = "0%";
    verdict.textContent = snapshotSummary(getSelectedItem()?.latest).notice;
    return;
  }

  const clampPct = (y) => Math.max(0, Math.min(100, (y / 7.0) * 100));
  const y = Number(grossYield);
  const gPct = clampPct(y);
  pin.style.left = `${gPct}%`;
  pinLbl.textContent = `毛 ${fmt(y, 2, "%")}`;
  pin.classList.remove("hidden");
  if (glow) glow.style.width = `${gPct}%`;

  if (netYield !== null && netYield !== undefined) {
    const ny = Number(netYield);
    netPin.style.left = `${clampPct(ny)}%`;
    netLbl.textContent = `净 ${fmt(ny, 2, "%")}`;
    netPin.classList.remove("hidden");
  } else {
    netPin.classList.add("hidden");
  }

  const refY = netYield !== null && netYield !== undefined ? Number(netYield) : y;
  let desc = "";
  if (refY >= 4.5) desc = `净回报超过 4.5%（毛 1:${Math.round(ratioN || 0)}），现金流显著优于商贷`;
  else if (refY >= 3.1) desc = `净回报高于 3.1% 商贷利率参照，具备正向现金流安全垫`;
  else if (refY >= 2.0) desc = `净回报介于国债与商贷利率之间，租金回报处于中等区间`;
  else desc = `净回报低于 2.0%，房价偏高或以自住/改善属性为主`;
  verdict.textContent = desc;
}

export function renderNetWaterfall() {
  const box = $("netWaterfallBox");
  if (!box) return;
  const item = getSelectedItem();
  const s = item && item.latest;
  if (!s || !s.rent_unit_median || !(s.sale_unit_median || s.fang_benchmark_price)) {
    box.innerHTML = '<div class="empty-hint">暂无足够挂牌单价数据以测算净回报拆解</div>';
    return;
  }
  const saleBasis = Number(s.sale_unit_median || s.fang_benchmark_price);
  const rentUnit = Number(s.rent_unit_median);
  const disc = Number($("npDiscount").value) || 0;
  const vac = Number($("npVacancy").value) || 0;
  const hold = Number($("npHolding").value) || 0;
  const tx = Number($("npTxCost").value) || 0;
  const res = computeNetYieldPreview(saleBasis, rentUnit, disc, vac, hold, tx);
  if (!res) return;
  const grossAnnual = rentUnit * 12;
  const grossYield = (grossAnnual / saleBasis) * 100;
  const dragBps = Math.round((res.netYield - grossYield) * 100);
  box.innerHTML = `
    <div class="wf-card">
      <div class="wf-k">1. 挂牌毛年租</div>
      <div class="wf-v tabular">${fmt(grossAnnual, 1, " 元/㎡")}</div>
      <div class="wf-sub tabular">月租 ${fmt(rentUnit, 2)} × 12 个月</div>
    </div>
    <div class="wf-card">
      <div class="wf-k">2. 扣空置与持有费后净年租</div>
      <div class="wf-v tabular" style="color:var(--river)">${fmt(res.effRent, 1, " 元/㎡")}</div>
      <div class="wf-sub tabular">空置 ${fmt(vac, 1)} 月 · 持有费 ${fmt(hold, 0)} 元/㎡</div>
    </div>
    <div class="wf-card">
      <div class="wf-k">3. 折让加税费后综合成本</div>
      <div class="wf-v tabular">${fmt(res.effSale, 0, " 元/㎡")}</div>
      <div class="wf-sub tabular">挂牌 ${fmt(saleBasis, 0)} × (1-${disc}%) × (1+${tx}%)</div>
    </div>
    <div class="wf-card">
      <div class="wf-k">4. 折算真实净租售比</div>
      <div class="wf-v tabular" style="color:var(--accent)">${fmt(res.netYield, 2, "%")}</div>
      <div class="wf-sub tabular">净回本 ${fmt(res.netPayback, 1, " 年")} · 较毛回报 ${dragBps}bp</div>
    </div>
  `;
}

export function renderTrendChart() {
  const box = $("trendChartBox");
  const metric = state.trendMetric;
  const hasSnapshots = state.selectedHistory?.length || getSelectedItem()?.latest;

  if (metric === "district_12m_price") {
    const item = getSelectedItem();
    const dist = item && item.community ? item.community.district : "";
    const mHist = (state.overview && state.overview.market_price_history) || [];
    const matched = mHist.find((m) => m.scope_name === dist) || mHist.find((m) => m.scope_name === "全城");
    if (!matched) {
      box.innerHTML = '<div class="empty-hint">暂无该区域近 12 个月官方月度房价历史，可在「区域对比」点击「刷新月度历史」拉取。</div>';
      return;
    }
    const chg = matched.change_pct != null ? `${matched.change_pct >= 0 ? "+" : ""}${matched.change_pct.toFixed(2)}%` : "—";
    if ($("trendSubtitle")) {
      $("trendSubtitle").textContent = `${matched.source_label || `${matched.scope_name}官方月度二手房均价`}（外部月度参考口径 · 12 个月变动 ${chg}，柱状为月参考成交量）`;
    }
    box.innerHTML = `<div class="macro-svg-wrap" id="detailPrice12mSvg">${buildMarketPriceSvg([matched], 760, 215)}</div>`;
    bindMarketHistoryTooltips($("detailPrice12mSvg"));
    return;
  }

  if (metric === "inventory") {
    const rows = (state.selectedHistory || []).filter(
      (h) => h.sale_count_valid != null || h.rent_count_valid != null
    );
    if (!rows.length) {
      box.innerHTML = hasSnapshots
        ? '<div class="empty-hint">暂无可展示的挂牌库存数据。</div>'
        : '<div class="empty-hint">暂无挂牌库存快照数据，点击上方「采集此小区」立即获取今日数据。</div>';
      return;
    }
    if ($("trendSubtitle")) {
      $("trendSubtitle").textContent = "按日追踪有效在售（主色）与整租（蓝线）挂牌套数变化，观察库存堆积或去化动向";
    }
    const W = 780;
    const H = 220;
    const pad = { top: 20, right: 24, bottom: 32, left: 56 };
    const cw = W - pad.left - pad.right;
    const ch = H - pad.top - pad.bottom;
    const vals = rows.flatMap((r) => [Number(r.sale_count_valid || 0), Number(r.rent_count_valid || 0)]);
    const maxV = Math.max(5, Math.ceil(Math.max(...vals) * 1.15));
    const xOf = (i) => (rows.length === 1 ? pad.left + cw / 2 : pad.left + (i / (rows.length - 1)) * cw);
    const yOf = (v) => pad.top + ch - (v / maxV) * ch;
    const gridLines = [0, 0.25, 0.5, 0.75, 1].map((t) => {
      const v = maxV * (1 - t);
      const y = pad.top + ch * t;
      return `<line x1="${pad.left}" y1="${y}" x2="${W - pad.right}" y2="${y}" stroke="var(--chart-grid)" stroke-width="1" />
              <text x="${pad.left - 8}" y="${y + 4}" text-anchor="end" fill="var(--ink-muted)" font-size="11">${Math.round(v)}</text>`;
    });
    const sPts = rows.map((r, i) => ({ x: xOf(i), y: yOf(Number(r.sale_count_valid || 0)), r }));
    const rPts = rows.map((r, i) => ({ x: xOf(i), y: yOf(Number(r.rent_count_valid || 0)), r }));
    const sLine = sPts.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(" ");
    const rLine = rPts.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(" ");
    const step = Math.max(1, Math.ceil(rows.length / 7));
    const xLabels = sPts
      .filter((_, i) => i % step === 0 || i === sPts.length - 1)
      .map(
        (p) =>
          `<text x="${p.x}" y="${H - 8}" text-anchor="middle" fill="var(--ink-muted)" font-size="11">${p.r.snapshot_date.slice(5)}</text>`
      );
    const dots = sPts
      .map(
        (p, idx) =>
          `<g class="inv-pt" data-idx="${idx}" style="cursor:pointer">
            <circle cx="${p.x.toFixed(1)}" cy="${p.y.toFixed(1)}" r="4.2" fill="var(--accent)" stroke="var(--dot-stroke)" stroke-width="1.8" />
            <circle cx="${rPts[idx].x.toFixed(1)}" cy="${rPts[idx].y.toFixed(1)}" r="4.2" fill="var(--river)" stroke="var(--dot-stroke)" stroke-width="1.8" />
          </g>`
      )
      .join("");
    box.innerHTML = `<svg viewBox="0 0 ${W} ${H}" style="width:100%;height:auto;display:block">
      ${gridLines.join("")}
      ${sPts.length >= 2 ? `<polyline fill="none" stroke="var(--accent)" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" points="${sLine}" />` : ""}
      ${rPts.length >= 2 ? `<polyline fill="none" stroke="var(--river)" stroke-width="2.2" stroke-dasharray="5 3" stroke-linecap="round" stroke-linejoin="round" points="${rLine}" />` : ""}
      ${dots}
      ${xLabels.join("")}
    </svg><div class="chart-tooltip hidden" id="trendTooltip"></div>`;
    const tip = $("trendTooltip");
    box.querySelectorAll(".inv-pt").forEach((el) => {
      el.addEventListener("mouseenter", (ev) => {
        const r = rows[Number(el.dataset.idx)];
        tip.innerHTML = `<strong>${r.snapshot_date}</strong><br/>有效在售：${r.sale_count_valid} 套<br/>有效整租：${r.rent_count_valid} 套`;
        tip.classList.remove("hidden");
        const rect = box.getBoundingClientRect();
        tip.style.left = `${Math.min(rect.width - 190, Math.max(8, ev.clientX - rect.left + 14))}px`;
        tip.style.top = `${Math.max(8, ev.clientY - rect.top - 58)}px`;
      });
      el.addEventListener("mouseleave", () => tip.classList.add("hidden"));
    });
    return;
  }

  if ($("trendSubtitle")) {
    $("trendSubtitle").textContent = "按日沉淀本地真实快照，持续观察毛/净租售比与挂牌价变动";
  }
  const rows = (state.selectedHistory || []).filter(
    (h) => h[metric] !== null && h[metric] !== undefined
  );

  if (!rows.length) {
    box.innerHTML = hasSnapshots
      ? '<div class="empty-hint">当前指标暂无有效数据。</div>'
      : '<div class="empty-hint">暂无历史快照数据，点击上方「采集此小区」立即获取今日数据。</div>';
    return;
  }

  const metricMeta = {
    annual_yield_pct: { label: "毛年化租售比", unit: "%", digits: 2, color: "var(--accent)" },
    net_annual_yield_pct: { label: "净年化租售比", unit: "%", digits: 2, color: "var(--river)" },
    sale_unit_median: { label: "二手房单价中位数", unit: " 元/㎡", digits: 0, color: "var(--accent)" },
    rent_unit_median: { label: "整租单价中位数", unit: " 元/㎡·月", digits: 2, color: "var(--accent)" },
    price_to_monthly_rent: { label: "月租售比 1:N", unit: " 月", digits: 0, color: "var(--river)" },
  }[metric];

  const W = 780;
  const H = 220;
  const pad = { top: 20, right: 24, bottom: 32, left: 66 };
  const cw = W - pad.left - pad.right;
  const ch = H - pad.top - pad.bottom;

  const vals = rows.map((r) => Number(r[metric]));
  let minV = Math.min(...vals);
  let maxV = Math.max(...vals);
  if (minV === maxV) {
    const margin = Math.max(Math.abs(minV) * 0.08, 0.5);
    minV -= margin;
    maxV += margin;
  } else {
    const span = maxV - minV;
    minV -= span * 0.14;
    maxV += span * 0.14;
  }

  const xOf = (i) =>
    rows.length === 1 ? pad.left + cw / 2 : pad.left + (i / (rows.length - 1)) * cw;
  const yOf = (v) => pad.top + ch - ((v - minV) / (maxV - minV)) * ch;

  const gridLines = [0, 0.25, 0.5, 0.75, 1].map((t) => {
    const v = minV + (maxV - minV) * (1 - t);
    const y = pad.top + ch * t;
    return `<line x1="${pad.left}" y1="${y}" x2="${W - pad.right}" y2="${y}" stroke="var(--chart-grid)" stroke-width="1" />
            <text x="${pad.left - 8}" y="${y + 4}" text-anchor="end" fill="var(--ink-muted)" font-size="11">${fmt(v, metricMeta.digits)}</text>`;
  });

  const pts = rows.map((r, i) => ({ x: xOf(i), y: yOf(Number(r[metric])), row: r }));
  const polyPts = pts.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(" ");
  const areaPath =
    pts.length >= 2
      ? `M ${pts[0].x},${pad.top + ch} L ${polyPts} L ${pts[pts.length - 1].x},${pad.top + ch} Z`
      : "";

  const step = Math.max(1, Math.ceil(rows.length / 7));
  const xLabels = pts
    .filter((_, i) => i % step === 0 || i === pts.length - 1)
    .map(
      (p) =>
        `<text x="${p.x}" y="${H - 8}" text-anchor="middle" fill="var(--ink-muted)" font-size="11">${p.row.snapshot_date.slice(5)}</text>`
    );

  const circles = pts
    .map(
      (p, idx) =>
        `<g class="trend-pt" data-idx="${idx}" style="cursor:pointer">
           <circle cx="${p.x.toFixed(1)}" cy="${p.y.toFixed(1)}" r="${rows.length === 1 ? 12 : 9}" fill="${metricMeta.color}" fill-opacity="0.18" />
           <circle cx="${p.x.toFixed(1)}" cy="${p.y.toFixed(1)}" r="${rows.length === 1 ? 6 : 4.2}" fill="${metricMeta.color}" stroke="var(--dot-stroke)" stroke-width="2" />
         </g>`
    )
    .join("");

  const singleNote =
    rows.length === 1
      ? `<text x="${pad.left + cw / 2}" y="${pad.top + ch - 10}" text-anchor="middle" fill="var(--ink-muted)" font-size="12">已记录首日基准快照（${rows[0].snapshot_date}：${fmt(vals[0], metricMeta.digits, metricMeta.unit)}），每日自动采集后将形成连续走势</text>`
      : "";

  const gradId = `trendGrad_${metric}`;
  box.innerHTML = `<svg viewBox="0 0 ${W} ${H}" style="width:100%;height:auto;display:block">
    <defs>
      <linearGradient id="${gradId}" x1="0" y1="0" x2="0" y2="1">
        <stop offset="0%" style="stop-color:${metricMeta.color};stop-opacity:0.26" />
        <stop offset="100%" style="stop-color:${metricMeta.color};stop-opacity:0.01" />
      </linearGradient>
    </defs>
    ${gridLines.join("")}
    ${areaPath ? `<path d="${areaPath}" fill="url(#${gradId})" />` : ""}
    ${pts.length >= 2 ? `<polyline class="trend-line-draw" fill="none" stroke="${metricMeta.color}" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" points="${polyPts}" />` : ""}
    ${circles}
    ${xLabels.join("")}
    ${singleNote}
  </svg><div class="chart-tooltip hidden" id="trendTooltip"></div>`;

  const tip = $("trendTooltip");
  box.querySelectorAll(".trend-pt").forEach((el) => {
    el.addEventListener("mouseenter", (ev) => {
      const r = rows[Number(el.dataset.idx)];
      tip.innerHTML = `<strong>${r.snapshot_date}</strong><br/>${metricMeta.label}：${fmt(r[metric], metricMeta.digits, metricMeta.unit)}<br/>有效样本：售 ${r.sale_count_valid} 套 / 租 ${r.rent_count_valid} 套`;
      tip.classList.remove("hidden");
      const rect = box.getBoundingClientRect();
      tip.style.left = `${Math.min(rect.width - 210, Math.max(8, ev.clientX - rect.left + 14))}px`;
      tip.style.top = `${Math.max(8, ev.clientY - rect.top - 58)}px`;
    });
    el.addEventListener("mouseleave", () => tip.classList.add("hidden"));
  });
}

export function renderScatterChart(listings, type) {
  const box = $("scatterChartBox");
  const pts = listings.filter(
    (r) =>
      !r.excluded_reason &&
      r.area_sqm &&
      (type === "sale" ? r.unit_price_sqm : r.rent_per_sqm_month)
  );
  if (pts.length < 2) {
    box.classList.add("hidden");
    return;
  }
  box.classList.remove("hidden");

  const W = 760;
  const H = 160;
  const pad = { top: 14, right: 20, bottom: 26, left: 60 };
  const cw = W - pad.left - pad.right;
  const ch = H - pad.top - pad.bottom;

  const xs = pts.map((r) => Number(r.area_sqm));
  const ys = pts.map((r) => Number(type === "sale" ? r.unit_price_sqm : r.rent_per_sqm_month));
  let minX = Math.min(...xs);
  let maxX = Math.max(...xs);
  let minY = Math.min(...ys);
  let maxY = Math.max(...ys);
  if (minX === maxX) {
    minX -= 5;
    maxX += 5;
  }
  if (minY === maxY) {
    minY *= 0.9;
    maxY *= 1.1;
  }
  const padX = (maxX - minX) * 0.08;
  const padY = (maxY - minY) * 0.14;
  minX -= padX;
  maxX += padX;
  minY -= padY;
  maxY += padY;

  const xOf = (v) => pad.left + ((v - minX) / (maxX - minX)) * cw;
  const yOf = (v) => pad.top + ch - ((v - minY) / (maxY - minY)) * ch;

  const yTicks = [0, 0.5, 1].map((t) => {
    const v = minY + (maxY - minY) * (1 - t);
    const y = pad.top + ch * t;
    return `<line x1="${pad.left}" y1="${y}" x2="${W - pad.right}" y2="${y}" stroke="var(--chart-grid)" />
            <text x="${pad.left - 6}" y="${y + 4}" text-anchor="end" fill="var(--ink-muted)" font-size="10.5">${fmt(v, type === "sale" ? 0 : 1)}</text>`;
  });

  const dots = pts.map((r, idx) => {
    const cx = xOf(Number(r.area_sqm));
    const cy = yOf(Number(type === "sale" ? r.unit_price_sqm : r.rent_per_sqm_month));
    const fill = r.is_outlier ? "var(--warn)" : "var(--accent)";
    return `<circle class="scatter-dot" data-pidx="${idx}" cx="${cx.toFixed(1)}" cy="${cy.toFixed(1)}" r="4.6" fill="${fill}" fill-opacity="0.82" stroke="var(--dot-stroke)" stroke-width="1.2" />`;
  });

  const srcCounts = new Map();
  pts.forEach((r) => {
    const cid = canonicalSourceId(r.source);
    srcCounts.set(cid, (srcCounts.get(cid) || 0) + 1);
  });
  const srcSummary = Array.from(srcCounts.entries())
    .map(([cid, cnt]) => renderSourceBadge(cid, { compact: true, suffix: cnt }))
    .join("");
  const unitLbl = type === "sale" ? "挂牌单价 (元/㎡) vs 面积 (㎡)" : "单位月租 (元/㎡·月) vs 面积 (㎡)";
  box.innerHTML = `<div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:6px;font-size:11.5px;color:var(--ink-secondary);margin-bottom:4px">
    <span class="inline-badge-row"><span>${unitLbl}</span>${srcSummary ? `<span class="source-badge-group">${srcSummary}</span>` : ""}</span>
    <span><span style="color:var(--accent)">●</span> 正常参与统计 &nbsp; <span style="color:var(--warn)">●</span> IQR 异常值已标红</span>
  </div>
  <svg viewBox="0 0 ${W} ${H}" style="width:100%;height:auto;display:block">
    ${yTicks.join("")}
    ${dots.join("")}
    <text x="${pad.left}" y="${H - 6}" fill="var(--ink-muted)" font-size="10.5">${fmt(minX + padX, 0)}㎡</text>
    <text x="${W - pad.right}" y="${H - 6}" text-anchor="end" fill="var(--ink-muted)" font-size="10.5">${fmt(maxX - padX, 0)}㎡</text>
  </svg>
  <div class="chart-tooltip hidden" id="scatterTooltip"></div>`;

  const tip = $("scatterTooltip");
  box.querySelectorAll(".scatter-dot").forEach((dot) => {
    dot.addEventListener("mouseenter", (ev) => {
      const r = pts[Number(dot.dataset.pidx)];
      dot.setAttribute("r", "7");
      const mainLine =
        type === "sale"
          ? `${fmt(r.area_sqm, 1, "㎡")} · ${fmt(r.total_price_wan, 1, "万")}（${fmt(r.unit_price_sqm, 0, " 元/㎡")}）`
          : `${fmt(r.area_sqm, 1, "㎡")} · ${fmt(r.monthly_rent, 0, "元/月")}（${fmt(r.rent_per_sqm_month, 2, " 元/㎡·月")}）`;
      const flag = r.is_outlier ? '<span style="color:var(--warn)"> · IQR 异常值</span>' : "";
      const dotSrc = renderSourceBadge(r.source || "", true);
      tip.innerHTML = `<div class="scatter-tip-head">${dotSrc}<strong>${escapeHtml((r.title || r.community_label || "").slice(0, 26))}</strong></div>${mainLine}${flag}`;
      tip.classList.remove("hidden");
      const rect = box.getBoundingClientRect();
      tip.style.left = `${Math.min(rect.width - 240, Math.max(8, ev.clientX - rect.left + 12))}px`;
      tip.style.top = `${Math.max(8, ev.clientY - rect.top - 54)}px`;
    });
    dot.addEventListener("mouseleave", () => {
      dot.setAttribute("r", "4.6");
      tip.classList.add("hidden");
    });
  });
}
