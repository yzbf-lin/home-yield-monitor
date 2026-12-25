import {
  APP_VERSION_FALLBACK,
  THEME_PALETTES,
  MODAL_IDS,
  MARKET_SCOPE_ORDER,
  SEGMENT_LABELS,
  SOURCE_LABELS,
  STRATEGY_LABELS,
  EXCLUDED_LABELS,
  UPDATE_STATE_LABELS,
  fmt,
  median,
  escapeHtml,
  formatBytes,
  parseKeywordList,
  candidateSearchFields,
  activeSourcesForStrategy,
  renderSourceBadge,
  getSnapshotSources,
  snapshotSummary,
  syncCompletionMessage,
  renderSourceListBadges,
  renderSnapshotSourceBadges,
  normalizeListingUrl,
  computeNetYieldPreview,
  listingTrackingKey,
  assetGradeClass,
  sortItems,
  scopeColor,
  isUpdateAvailableState,
  buildDailyMacroSeries,
} from "./js/format.js";
import {
  isTauriApp,
  isDesktopMode,
  api,
  openExternalUrl,
  hideWindowToTray,
  exportNativeData,
} from "./js/api.js";
import {
  state,
  getSelectedItem,
  $,
  REDUCED_MOTION,
  showToast,
  openModal,
  closeModal,
  anyModalOpen,
  updateGlider,
  updateAllGliders,
  animateValue,
  retriggerReveal,
  renderDelta,
  initSpecularTracking,
} from "./js/ui.js";
import {
  renderSparklineSvg,
  buildMarketPriceSvg,
  bindMarketHistoryTooltips,
  renderTrendChart,
  renderScatterChart,
  renderRuler,
  renderNetWaterfall,
  renderDistrictDispersionBox,
  renderMacroTrendPanel,
} from "./js/charts.js";
import {
  updateTopbarSourcePill,
  syncOpenSourceModalHealth,
  bindSourceEvents,
} from "./js/sources.js";
import {
  refreshMarketInsights,
  renderMarketRadarPanel,
  renderAssetAssessmentCard,
  syncLeverageInputs,
  renderLeveragePreview,
  renderRoomCohortHtml,
  renderAlertSettingsForm,
  bindInsightsEvents,
} from "./js/insights.js";
import {
  initTheme,
  applyTheme,
  findPalette,
  getThemeState,
  toggleLightDark,
  updateTitlebarContext,
  syncCloseButtonHint,
  initDesktopTitlebar,
  bindThemeEvents,
} from "./js/chrome.js";
import {
  renderCityMapView,
  renderDetailLocationCard,
  openCommunityOnMap,
  openDistrictOnMap,
  redrawMapsForTheme,
  clearRenderedMapTiles,
  syncGeocodeStateFromOverview,
  cancelManualPinPick,
  bindMapEvents,
} from "./js/map.js";

function renderDesktopModal(st) {
  const nativeTauri = isTauriApp();
  const runningDesktop = isDesktopMode();
  const modeBadge = nativeTauri
    ? '<span class="tag-pill tag-ok">Tauri v2 原生桌面应用（零 Python）</span>'
    : runningDesktop
      ? '<span class="tag-pill tag-ok">Desktop 独立桌面模式</span>'
      : '<span class="tag-pill tag-muted">Rust 内置服务 · 浏览器预览模式</span>';
  $("desktopStatusBox").innerHTML = `
    <div><strong>当前运行形态：</strong>${modeBadge}</div>
    <div><strong>原生桌面内核：</strong>${escapeHtml(st.runtime || "Tauri v2 (Rust + Windows WebView2)")}</div>
    <div><strong>可执行程序：</strong><code>${escapeHtml(st.native_exe || "home-viewer.exe")}</code>（独立单文件，无需 Python 运行时）</div>
  `;

  const labels = {
    workspace: "项目根目录快捷方式（可直接固定到任务栏）",
    start_menu: "Windows 开始菜单（按 Win 键搜「小区租售比」）",
    desktop: "Windows 桌面图标（双击直开）",
  };
  const sc = st.shortcuts || {};
  $("desktopShortcutRows").innerHTML = ["workspace", "start_menu", "desktop"]
    .filter((k) => sc[k])
    .map((k) => {
      const info = sc[k];
      const badge = info.exists
        ? '<span class="tag-pill tag-ok">已创建</span>'
        : '<span class="tag-pill tag-muted">未创建</span>';
      return `<div class="shortcut-row">
        <div class="shortcut-meta">
          <strong>${labels[k]}</strong>
          <span class="shortcut-path" title="${escapeHtml(info.path)}">${escapeHtml(info.path)}</span>
        </div>
        ${badge}
      </div>`;
    })
    .join("");
}

async function openDesktopModal() {
  openModal("desktopModal");
  $("desktopStatusBox").textContent = "正在检测桌面运行环境…";
  try {
    const st = await api("/api/desktop/status");
    renderDesktopModal(st);
  } catch (err) {
    $("desktopStatusBox").textContent = `加载桌面状态失败：${err.message}`;
  }
}

async function mutateDesktopShortcut(payload, okMsg) {
  try {
    const res = await api("/api/desktop/shortcut", {
      method: "POST",
      body: JSON.stringify(payload),
    });
    if (!res.ok) throw new Error(res.error || "操作失败");
    if (res.status) renderDesktopModal(res.status);
    showToast(okMsg);
  } catch (err) {
    showToast(`快捷方式操作失败：${err.message}`);
  }
}

function stepSidebarSelection(delta) {
  const items = Array.from(document.querySelectorAll("#watchlistContainer .watch-item"));
  if (!items.length) return;
  const cids = items.map((el) => Number(el.dataset.cid));
  let idx = state.viewMode === "detail" ? cids.indexOf(state.selectedId) : -1;
  if (idx === -1) {
    idx = delta > 0 ? 0 : cids.length - 1;
  } else {
    idx = Math.max(0, Math.min(cids.length - 1, idx + delta));
  }
  selectCommunity(cids[idx]);
  requestAnimationFrame(() => {
    const activeEl = document.querySelector("#watchlistContainer .watch-item.active");
    if (activeEl) {
      activeEl.scrollIntoView({ block: "nearest", behavior: REDUCED_MOTION ? "auto" : "smooth" });
    }
  });
}

function switchAddModalTab(tabName) {
  state.addModalTab = tabName || "single";
  const tabsWrap = $("addModeTabs");
  if (tabsWrap) {
    tabsWrap.querySelectorAll(".seg-btn").forEach((b) => {
      const active = b.dataset.addtab === state.addModalTab;
      b.classList.toggle("active", active);
      b.setAttribute("aria-selected", String(active));
    });
  }
  if ($("addTabSingle")) $("addTabSingle").classList.toggle("hidden", state.addModalTab !== "single");
  if ($("addTabExpand")) $("addTabExpand").classList.toggle("hidden", state.addModalTab !== "expand");
  if ($("addTabPaste")) $("addTabPaste").classList.toggle("hidden", state.addModalTab !== "paste");
  requestAnimationFrame(() => updateGlider("addModeTabs"));
}

function openAddModal(initialTab = "single", presetDistrict = null, autoFetch = false) {
  const tab = typeof initialTab === "string" ? initialTab : "single";
  $("addCommunityForm").reset();
  $("fDedupSimilar").checked = true;
  $("fSyncNow").checked = true;
  setRoomChips("fRoomChips", []);
  $("liveSearchResults").classList.add("hidden");
  $("addFormError").textContent = "";
  if ($("expFormError")) $("expFormError").textContent = "";
  if ($("pasteFormError")) $("pasteFormError").textContent = "";
  if ($("pasteResultBox")) $("pasteResultBox").classList.add("hidden");
  if (presetDistrict && $("expDistrict")) {
    $("expDistrict").value = presetDistrict;
    document.querySelectorAll("#expQuickDistricts [data-exp-dist]").forEach((b) => {
      b.classList.toggle("active", b.dataset.expDist === presetDistrict);
    });
  }
  loadCityDatalist();
  openModal("addModal");
  switchAddModalTab(tab);
  if (tab === "expand" && autoFetch) {
    handleFetchDistrictHot();
  }
}

function renderTopStatus() {
  const ov = state.overview;
  if (!ov) return;
  updateTitlebarContext();

  const ss = ov.source_status;
  if (ss) {
    updateTopbarSourcePill(ss.config, ss.sources, ss.telemetry);
  }

  const runs = ov.recent_runs || [];
  if (runs.length > 0) {
    const r = runs[0];
    const suffix =
      r.status === "interrupted"
        ? " · 已中断"
        : r.status === "running"
          ? " · 进行中"
          : r.status === "failed"
            ? " · 失败"
            : "";
    const rawTs = String(r.finished_at || r.started_at || "");
    const shortTs = /^\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}/.test(rawTs) ? rawTs.slice(5, 16) : rawTs;
    $("lastRunSummary").textContent = `采集 ${shortTs} (${r.succeeded}/${r.total_communities}${suffix})`;
    $("lastRunSummary").title = `最近采集：${rawTs}（${r.succeeded}/${r.total_communities}${suffix}）`;
  } else {
    $("lastRunSummary").textContent = "尚未执行采集";
    $("lastRunSummary").title = "尚未执行采集";
  }
  if (state.viewMode === "settings") {
    renderSettingsHubSummaries();
  }
}

function renderSyncPlatformProgress(syncState) {
  const pillsEl = $("syncPlatformPills");
  const alertBtn = $("syncAlertBadge");
  if (pillsEl) {
    const pp = (syncState && syncState.platform_progress) || [];
    if (pp.length) {
      pillsEl.innerHTML = pp
        .map((p) => {
          const cls =
            p.state === "circuit_open"
              ? "sync-lane-pill is-err"
              : p.state === "degraded" || p.state === "needs_cookie"
                ? "sync-lane-pill is-warn"
                : p.state === "done"
                  ? "sync-lane-pill is-done"
                  : "sync-lane-pill";
          const suffix =
            p.state === "circuit_open"
              ? " 熔断"
              : p.state === "needs_cookie"
                ? " 需Cookie"
                : p.state === "degraded"
                  ? " 降级"
                  : p.state === "done"
                    ? " ✓"
                    : "";
          return `<span class="${cls}" title="${escapeHtml(p.current_item || p.name)}">${escapeHtml(p.name)} ${p.completed}/${p.total}${suffix}</span>`;
        })
        .join("");
    } else {
      pillsEl.innerHTML = "";
    }
  }

  if (alertBtn) {
    const cfg = state.overview && state.overview.source_status && state.overview.source_status.config;
    const activeSet = cfg ? new Set(activeSourcesForStrategy(cfg)) : null;
    const health = (syncState && syncState.source_health && syncState.source_health.by_source) || {};
    const broken = Object.entries(health)
      .filter(
        ([sid, h]) =>
          (!activeSet || activeSet.has(sid)) &&
          (h.state === "circuit_open" || h.state === "degraded")
      )
      .map(([, h]) => h);
    if (broken.length > 0) {
      const names = broken.map((h) => `${h.name}(${h.state === "circuit_open" ? "熔断" : "降级"})`).join("、");
      alertBtn.textContent = `⚠ 源状态变化：${names}`;
      alertBtn.classList.remove("hidden");
    } else {
      alertBtn.classList.add("hidden");
    }
  }

  if (syncState && syncState.source_health && state.overview && state.overview.source_status) {
    updateTopbarSourcePill(
      state.overview.source_status.config,
      state.overview.source_status.sources,
      syncState.source_health
    );
    syncOpenSourceModalHealth(syncState);
  }
}

function renderDistrictChips() {
  const ov = state.overview;
  if (!ov) return;
  const counts = new Map();
  for (const it of ov.items) {
    const d = it.community.district || "未分区";
    counts.set(d, (counts.get(d) || 0) + 1);
  }
  const order = ["高新区", "仓山区", "台江区", "鼓楼区", "晋安区"];
  const districts = Array.from(counts.keys()).sort((a, b) => {
    const ia = order.indexOf(a);
    const ib = order.indexOf(b);
    if (ia !== -1 || ib !== -1) return (ia === -1 ? 99 : ia) - (ib === -1 ? 99 : ib);
    return a.localeCompare(b, "zh-CN");
  });

  if (state.selectedDistrict !== "ALL" && !counts.has(state.selectedDistrict)) {
    state.selectedDistrict = "ALL";
  }

  const box = $("districtChips");
  const chips = [
    `<button type="button" class="dist-chip ${state.selectedDistrict === "ALL" ? "active" : ""}" data-dist="ALL">全部 ${ov.items.length}</button>`,
    ...districts.map(
      (d) =>
        `<button type="button" class="dist-chip ${state.selectedDistrict === d ? "active" : ""}" data-dist="${escapeHtml(d)}">${escapeHtml(d)} ${counts.get(d)}</button>`
    ),
  ];
  box.innerHTML = chips.join("");
  box.querySelectorAll(".dist-chip").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.selectedDistrict = btn.dataset.dist;
      renderDistrictChips();
      renderSidebar();
      if (state.viewMode === "map") {
        renderCityMapView({
          refit: state.selectedDistrict === "ALL",
          focusDistrict: state.selectedDistrict === "ALL" ? null : state.selectedDistrict,
        });
      } else if (state.viewMode !== "detail") {
        renderOverviewPanorama();
      }
      updateTitlebarContext();
    });
  });
}

function toggleDistrictJump(district) {
  state.selectedDistrict = district === "ALL" || state.selectedDistrict === district ? "ALL" : district;
  renderDistrictChips();
  renderSidebar();
  renderOverviewPanorama();
  updateTitlebarContext();
}

async function handleRefreshMarketHistory() {
  try {
    showToast("正在拉取各区域近 12 个月官方月度房价历史…");
    const res = await api("/api/history/sync", {
      method: "POST",
      body: JSON.stringify({ force: true }),
    });
    await refreshOverview(true);
    showToast(`已更新 ${res.synced_scopes || 0} 个区域近 12 个月官方月度房价（共 ${res.total_points || 0} 个月度数据点）`);
  } catch (err) {
    showToast(`月度历史更新失败：${err.message}`);
  }
}

function renderOverviewPanorama() {
  const ov = state.overview;
  if (!ov) return;
  const summary = ov.district_summary || [];
  const distFilter = state.selectedDistrict;
  const scopedItems = ov.items.filter((it) =>
    distFilter === "ALL" ? true : (it.community.district || "未分区") === distFilter
  );

  const distinctTotal = new Set(
    ov.items.map((x) => x.community.fang_newcode || x.community.search_keyword)
  ).size;
  if ($("overviewCountTag")) $("overviewCountTag").textContent = `${distinctTotal} 个楼盘 · ${ov.items.length} 条赛道`;
  if ($("districtCompareNote")) $("districtCompareNote").textContent = `数据日期 ${ov.today}`;

  const validItems = scopedItems.filter((x) => x.latest && x.latest.annual_yield_pct !== null);
  const medGross = median(validItems.map((x) => x.latest.annual_yield_pct));
  const medNet = median(validItems.map((x) => x.latest.net_annual_yield_pct));
  const medSale = median(validItems.map((x) => x.latest.sale_unit_median));
  const medRent = median(validItems.map((x) => x.latest.rent_unit_median));
  const paybackYrs = medGross && medGross > 0 ? 100 / medGross : null;
  const ratioMonth = medSale && medRent && medRent > 0 ? Math.round(medSale / medRent) : null;
  const spreadPp = medGross != null && medNet != null ? medGross - medNet : null;

  if ($("ovGrossLabel")) {
    $("ovGrossLabel").textContent = distFilter === "ALL" ? "全城中位毛租售比" : `${distFilter}中位毛租售比`;
  }
  animateValue($("ovMedGross"), medGross, (v) => fmt(v, 2, "%"));
  if ($("ovMedGrossSub")) {
    $("ovMedGrossSub").textContent = `静态回本 ${fmt(paybackYrs, 1, " 年")} · 有效 ${validItems.length}/${scopedItems.length} 项`;
  }

  animateValue($("ovMedNet"), medNet, (v) => fmt(v, 2, "%"));
  if ($("ovMedNetSub")) {
    $("ovMedNetSub").textContent = `毛净利差 ${fmt(spreadPp, 2, "pp")} · 扣空置/税费/折让`;
  }

  const series = buildDailyMacroSeries(scopedItems);
  if (series.length >= 2) {
    const cur = series[series.length - 1];
    const prev = series[series.length - 2];
    renderDelta("ovMedGrossDelta", cur.gross != null && prev.gross != null ? Math.round((cur.gross - prev.gross) * 100) : null, "bp");
    renderDelta("ovMedNetDelta", cur.net != null && prev.net != null ? Math.round((cur.net - prev.net) * 100) : null, "bp");
  } else {
    renderDelta("ovMedGrossDelta", null, "bp");
    renderDelta("ovMedNetDelta", null, "bp");
  }

  animateValue(
    $("ovMedSale"),
    medSale,
    (v) => `${fmt(v, 0)}<span class="metric-unit">元/㎡</span>`
  );
  if ($("ovMedRentSub")) {
    $("ovMedRentSub").textContent = `整租 ${fmt(medRent, 2, " 元/㎡·月")}${ratioMonth ? ` · 月租售比 1:${ratioMonth}` : ""}`;
  }

  const bestTrack = sortItems(validItems, "gross_desc")[0];
  const topDist = summary[0];
  if (bestTrack) {
    animateValue($("ovTopYield"), bestTrack.latest.annual_yield_pct, (v) => fmt(v, 2, "%"));
    if ($("ovTopDistrict")) $("ovTopDistrict").textContent = bestTrack.community.district || (topDist ? topDist.district : "—");
    if ($("ovTopYieldName")) $("ovTopYieldName").textContent = bestTrack.community.display_name;
    const topCard = $("ovTopYieldCard");
    if (topCard) topCard.dataset.topCid = String(bestTrack.community.id);
  } else {
    $("ovTopYield").textContent = "—";
    if ($("ovTopDistrict")) $("ovTopDistrict").textContent = "—";
    if ($("ovTopYieldName")) $("ovTopYieldName").textContent = "—";
  }

  renderMacroTrendPanel(scopedItems, summary);

  const maxYield = Math.max(4.5, ...summary.map((d) => Number(d.median_gross_yield_pct || 0)));
  renderHomeDistrictAndTopTracks(summary, validItems, maxYield);
  renderDistrictComparisonPanel(ov, summary);
  renderLeaderboardPanel(scopedItems, distFilter);
  renderMarketRadarPanel();
  updateAllGliders();
}

function renderHomeDistrictAndTopTracks(summary, validItems, maxYield) {
  const miniBox = $("homeDistrictMiniBox");
  if (miniBox) {
    miniBox.innerHTML = summary.length
      ? summary
          .map((d) => {
            const g = Number(d.median_gross_yield_pct || 0);
            const n = Number(d.median_net_yield_pct || 0);
            const gw = Math.min(100, (g / maxYield) * 100).toFixed(1);
            const nw = Math.min(100, (n / maxYield) * 100).toFixed(1);
            return `<div class="mini-dist-row" data-jump-dist="${escapeHtml(d.district)}" title="点击按 ${escapeHtml(d.district)} 筛选">
              <span class="mini-dist-name">${escapeHtml(d.district)}</span>
              <div class="mini-dist-bars">
                <div class="mini-bar-track"><div class="mini-bar-gross" style="width:${gw}%"></div></div>
                <div class="mini-bar-track"><div class="mini-bar-net" style="width:${nw}%"></div></div>
              </div>
              <div class="mini-dist-val tabular">毛 ${fmt(g, 2, "%")}<small>净 ${fmt(n, 2, "%")}</small></div>
            </div>`;
          })
          .join("")
      : '<div class="empty-hint">暂无区域汇总数据</div>';

    miniBox.querySelectorAll("[data-jump-dist]").forEach((el) => {
      el.addEventListener("click", () => toggleDistrictJump(el.dataset.jumpDist));
    });
  }

  const topBox = $("homeTopTracksBox");
  if (topBox) {
    const top6 = sortItems(validItems, "gross_desc").slice(0, 6);
    topBox.innerHTML = top6.length
      ? top6
          .map((it, idx) => {
            const c = it.community;
            const s = it.latest;
            return `<button type="button" class="top-track-row" data-cid="${c.id}">
              <span class="top-rank-badge ${idx < 3 ? "rank-top" : ""} tabular">${idx + 1}</span>
              <div class="top-track-info">
                <div class="top-track-name">${escapeHtml(c.display_name)}</div>
                <div class="top-track-sub"><span>${escapeHtml(c.district || c.city)} · 售 ${fmt(s.sale_unit_median, 0)} / 租 ${fmt(s.rent_unit_median, 1)}</span>${renderSnapshotSourceBadges(s, true)}</div>
              </div>
              <div class="top-track-metrics tabular">
                <div class="top-track-gross">${fmt(s.annual_yield_pct, 2, "%")}</div>
                <div class="top-track-net">净 ${fmt(s.net_annual_yield_pct, 2, "%")}</div>
              </div>
            </button>`;
          })
          .join("")
      : '<div class="empty-hint">暂无排行数据</div>';

    topBox.querySelectorAll("[data-cid]").forEach((btn) => {
      btn.addEventListener("click", () => selectCommunity(Number(btn.dataset.cid)));
    });
  }
}

function renderDistrictComparisonPanel(ov, summary) {
  renderDistrictDispersionBox(summary, { onJumpDistrict: toggleDistrictJump });

  const mHistList = ov.market_price_history || [];
  const mHistByScope = new Map(mHistList.map((m) => [m.scope_name, m]));

  const distHistBox = $("districtPriceHistoryBox");
  if (distHistBox) {
    const sortedHist = mHistList.slice().sort((a, b) => {
      const ia = MARKET_SCOPE_ORDER.indexOf(a.scope_name);
      const ib = MARKET_SCOPE_ORDER.indexOf(b.scope_name);
      return (ia === -1 ? 99 : ia) - (ib === -1 ? 99 : ib);
    });
    if (sortedHist.length) {
      const leg = sortedHist
        .map(
          (s, i) =>
            `<span class="mhist-leg-item"><i class="mhist-leg-dot" style="background:${scopeColor(s.scope_name, i)}"></i>${escapeHtml(s.scope_name)} (${s.change_pct != null ? `${s.change_pct >= 0 ? "+" : ""}${s.change_pct.toFixed(1)}%` : "—"})</span>`
        )
        .join("");
      distHistBox.innerHTML = `<div class="mhist-legend" style="margin-top:8px">${leg}</div><div class="macro-svg-wrap" id="distPrice12mSvg">${buildMarketPriceSvg(sortedHist, 860, 210)}</div>`;
      bindMarketHistoryTooltips($("distPrice12mSvg"));
    } else {
      distHistBox.innerHTML = '<div class="empty-hint">暂无官方月度历史，点击右上角「刷新月度历史」拉取。</div>';
    }
  }

  $("districtSummaryTbody").innerHTML = summary
    .map((d) => {
      const top = d.top_community;
      const topCell = top
        ? `<button type="button" class="text-link" data-open-cid="${top.id}">${escapeHtml(top.display_name)} (${fmt(top.annual_yield_pct, 2, "%")})</button>`
        : "—";
      const mh = mHistByScope.get(d.district);
      const chgCell =
        mh && mh.change_pct != null
          ? `<span class="mhist-chg ${mh.change_pct >= 0 ? "up" : "dn"}">${mh.change_pct >= 0 ? "+" : ""}${mh.change_pct.toFixed(1)}%</span>`
          : "—";
      return `<tr>
        <td style="white-space:nowrap"><strong>${escapeHtml(d.city)} · ${escapeHtml(d.district)}</strong></td>
        <td class="num-col">${d.distinct_projects} / ${d.item_count}</td>
        <td class="num-col" style="color:var(--accent);font-weight:700">${fmt(d.median_gross_yield_pct, 2, "%")}</td>
        <td class="num-col" style="color:var(--river);font-weight:600">${fmt(d.median_net_yield_pct, 2, "%")}</td>
        <td class="num-col">${fmt(d.median_sale_unit, 0, " 元/㎡")}</td>
        <td class="num-col">${chgCell}</td>
        <td class="num-col">${fmt(d.median_rent_unit, 2, " 元/㎡·月")}</td>
        <td>${topCell}</td>
        <td>
          <div class="dist-row-actions">
            <button type="button" class="btn btn-glass btn-xs" data-map-city="${escapeHtml(d.city)}" data-map-dist="${escapeHtml(d.district)}" title="在城市版图中查看该区域">地图</button>
            <button type="button" class="btn btn-glass btn-xs" data-expand-dist="${escapeHtml(d.district)}" title="拉取该区热门小区 Top N 扩容">扩容</button>
            <button type="button" class="btn btn-ghost btn-xs" data-sync-dist="${escapeHtml(d.district)}" title="仅采集更新该区域小区">更新本区</button>
          </div>
        </td>
      </tr>`;
    })
    .join("");

  $("districtSummaryTbody").querySelectorAll("[data-open-cid]").forEach((btn) => {
    btn.addEventListener("click", () => selectCommunity(Number(btn.dataset.openCid)));
  });
  $("districtSummaryTbody").querySelectorAll("[data-map-dist]").forEach((btn) => {
    btn.addEventListener("click", () => openDistrictOnMap(btn.dataset.mapCity, btn.dataset.mapDist));
  });
  $("districtSummaryTbody").querySelectorAll("[data-expand-dist]").forEach((btn) => {
    btn.addEventListener("click", () => openAddModal("expand", btn.dataset.expandDist, true));
  });
  $("districtSummaryTbody").querySelectorAll("[data-sync-dist]").forEach((btn) => {
    btn.addEventListener("click", () => triggerDistrictSync(btn.dataset.syncDist));
  });
}

function renderLeaderboardPanel(scopedItems, distFilter) {
  const q = ($("sidebarFilter").value || "").trim().toLowerCase();
  const confFilter = state.lbConfFilter || "all";
  const filtered = scopedItems.filter((it) => {
    const ins = it.insights_summary || {};
    if (confFilter === "high" && ins.sample_confidence !== "high") return false;
    if (confFilter === "reliable" && ins.sample_confidence === "low") return false;
    if (!q) return true;
    const c = it.community;
    return (
      c.display_name.toLowerCase().includes(q) ||
      c.city.toLowerCase().includes(q) ||
      (c.district || "").toLowerCase().includes(q)
    );
  });
  const ranked = sortItems(filtered, state.lbSort);
  $("leaderboardTitle").textContent =
    distFilter === "ALL"
      ? `全部监控楼盘资产排行（${ranked.length} 项）`
      : `${distFilter} 监控楼盘资产排行（${ranked.length} 项）`;

  $("leaderboardTbody").innerHTML = ranked
    .map((it, idx) => {
      const c = it.community;
      const s = it.latest || {};
      const ins = it.insights_summary || {};
      const samples = it.latest ? `${s.sale_count_valid ?? 0}/${s.rent_count_valid ?? 0}` : "未采集";
      const srcHtml = renderSnapshotSourceBadges(s, true) || '<span style="color:var(--ink-muted)">—</span>';
      const gradeHtml = ins.grade
        ? `<span class="grade-pill ${assetGradeClass(ins.grade)}" title="收益${fmt(ins.yield_score, 1)} · 流动${fmt(ins.liquidity_score, 1)} · 质地${fmt(ins.durability_score, 1)}">${escapeHtml(ins.grade)} ${fmt(ins.total_score, 0)}</span>`
        : "—";
      const confCls =
        ins.sample_confidence === "high"
          ? "tag-ok"
          : ins.sample_confidence === "medium"
            ? "tag-muted"
            : "tag-warn";
      const confTag = ins.sample_confidence_label
        ? ` <span class="tag-pill ${confCls}" style="font-size:10.5px;padding:1px 5px">${escapeHtml(ins.sample_confidence_label)}</span>`
        : "";
      const dispDom = `${ins.dispersion_pct != null ? fmt(ins.dispersion_pct, 0, "%") : "—"} / ${ins.avg_sale_dom_days != null ? `${fmt(ins.avg_sale_dom_days, 0)}天` : "—"}`;
      return `<tr class="lb-row" data-cid="${c.id}">
        <td class="num-col" style="color:var(--ink-muted)">${idx + 1}</td>
        <td><span class="tag-pill tag-muted">${escapeHtml(c.district || c.city)}</span></td>
        <td>
          <div class="lb-name-cell">
            <strong>${escapeHtml(c.display_name)}</strong>
            <button type="button" class="inline-map-pin-btn" data-lb-map-cid="${c.id}" title="在城市地图中定位此小区" aria-label="在城市地图中定位">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <path d="M8 14s4.2-3.6 4.2-7.1a4.2 4.2 0 1 0-8.4 0C3.8 10.4 8 14 8 14Z" />
                <circle cx="8" cy="6.8" r="1.5" />
              </svg>
            </button>
          </div>
        </td>
        <td class="num-col">${gradeHtml}</td>
        <td>${srcHtml}</td>
        <td class="num-col" style="color:var(--accent);font-weight:700">${fmt(s.annual_yield_pct, 2, "%")}</td>
        <td class="num-col" style="color:var(--river);font-weight:600">${fmt(s.net_annual_yield_pct, 2, "%")}</td>
        <td class="num-col">${fmt(s.sale_unit_median, 0, " 元/㎡")}</td>
        <td class="num-col">${fmt(s.rent_unit_median, 2, " 元/㎡·月")}</td>
        <td class="num-col tabular" style="font-size:11.5px;color:var(--ink-secondary)">${dispDom}</td>
        <td class="num-col tabular">${samples}${confTag}</td>
      </tr>`;
    })
    .join("");

  $("leaderboardTbody").querySelectorAll(".lb-row").forEach((tr) => {
    tr.addEventListener("click", () => selectCommunity(Number(tr.dataset.cid)));
  });
  $("leaderboardTbody").querySelectorAll("[data-lb-map-cid]").forEach((btn) => {
    btn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      openCommunityOnMap(Number(btn.dataset.lbMapCid));
    });
  });
}

function applyDetailSubTab(tabName) {
  state.detailTab = tabName || "trend";
  const tabsWrap = $("detailSubTabs");
  if (tabsWrap) {
    tabsWrap.querySelectorAll(".seg-btn").forEach((b) => {
      const active = b.dataset.dtab === state.detailTab;
      b.classList.toggle("active", active);
      b.setAttribute("aria-selected", String(active));
    });
  }
  if ($("detailTabTrend")) $("detailTabTrend").classList.toggle("hidden", state.detailTab !== "trend");
  if ($("detailTabNetlab")) $("detailTabNetlab").classList.toggle("hidden", state.detailTab !== "netlab");
  if ($("detailTabAudit")) $("detailTabAudit").classList.toggle("hidden", state.detailTab !== "audit");
  if (state.detailTab === "netlab") {
    renderNetWaterfall();
    renderLeveragePreview();
  } else if (state.detailTab === "trend") {
    renderDetailLocationCard();
  }
  updateAllGliders();
}

function switchWorkspaceView(viewName, animate = true) {
  if (viewName === "settings") {
    if (state.viewMode !== "settings") {
      state.previousViewMode = state.viewMode || "overview";
    }
    state.viewMode = "settings";
    renderSidebar();
    applyViewMode(animate);
    refreshAppUpdateStatus(true);
    return;
  }
  if (viewName === "detail") {
    if (!state.selectedId && state.overview && state.overview.items.length) {
      selectCommunity(state.overview.items[0].community.id);
      return;
    }
    if (state.selectedId && state.viewMode !== "detail") {
      selectCommunity(state.selectedId);
      return;
    }
  }
  state.viewMode = viewName;
  renderSidebar();
  applyViewMode(animate);
}

function applyViewMode(animate = false) {
  const mode = state.viewMode || "overview";
  document.querySelectorAll("#primaryNav .pnav-btn").forEach((btn) => {
    const active = btn.dataset.view === mode;
    btn.classList.toggle("active", active);
    btn.setAttribute("aria-selected", String(active));
  });

  const btnSettings = $("btnOpenSettings");
  if (btnSettings) {
    const isSet = mode === "settings";
    btnSettings.classList.toggle("active", isSet);
    btnSettings.setAttribute("aria-pressed", String(isSet));
  }

  $("overviewContent").classList.toggle("hidden", mode !== "overview");
  $("districtsContent").classList.toggle("hidden", mode !== "districts");
  $("leaderboardContent").classList.toggle("hidden", mode !== "leaderboard");
  if ($("mapContent")) $("mapContent").classList.toggle("hidden", mode !== "map");
  if ($("settingsContent")) $("settingsContent").classList.toggle("hidden", mode !== "settings");

  if (mode === "detail") {
    renderDetailHeaderAndMetrics();
    applyDetailSubTab(state.detailTab);
    if (animate) retriggerReveal($("detailContent"));
  } else if (mode === "map") {
    $("emptyState").classList.add("hidden");
    $("detailContent").classList.add("hidden");
    renderCityMapView({ refit: false });
    if (animate && $("mapContent")) retriggerReveal($("mapContent"));
  } else if (mode === "settings") {
    $("emptyState").classList.add("hidden");
    $("detailContent").classList.add("hidden");
    renderSettingsView();
    if (animate && $("settingsContent")) retriggerReveal($("settingsContent"));
  } else {
    $("emptyState").classList.add("hidden");
    $("detailContent").classList.add("hidden");
    const targetEl =
      mode === "districts"
        ? $("districtsContent")
        : mode === "leaderboard"
          ? $("leaderboardContent")
          : $("overviewContent");
    if (animate) retriggerReveal(targetEl);
    renderOverviewPanorama();
  }
  updateAllGliders();
  updateTitlebarContext();
}

function renderSidebar() {
  const ov = state.overview;
  if (!ov) return;
  const q = ($("sidebarFilter").value || "").trim().toLowerCase();
  const filtered = ov.items.filter((it) => {
    const c = it.community;
    if (state.selectedDistrict !== "ALL" && (c.district || "未分区") !== state.selectedDistrict) {
      return false;
    }
    if (!q) return true;
    return (
      c.display_name.toLowerCase().includes(q) ||
      c.city.toLowerCase().includes(q) ||
      (c.district || "").toLowerCase().includes(q)
    );
  });
  const list = sortItems(filtered, state.sidebarSort);
  $("watchlistCount").textContent = `${list.length}/${ov.items.length}`;

  const container = $("watchlistContainer");
  if (!list.length) {
    container.innerHTML = '<div class="empty-hint">没有匹配的监控小区</div>';
    return;
  }

  container.innerHTML = list
    .map((it) => {
      const c = it.community;
      const s = it.latest;
      const active = state.viewMode === "detail" && c.id === state.selectedId ? "active" : "";
      const paused = c.enabled ? "" : "paused";
      const { yieldLabel, priceLine } = snapshotSummary(s);
      const yCls = s && s.annual_yield_pct >= 3.0 ? "" : "low";
      const netStr =
        s && s.net_annual_yield_pct !== null && s.net_annual_yield_pct !== undefined
          ? `净 ${fmt(s.net_annual_yield_pct, 2, "%")}`
          : s && s.price_to_monthly_rent
            ? `1:${Math.round(s.price_to_monthly_rent)}`
            : "—";
      const roomStr = c.room_counts && c.room_counts.length ? ` · ${c.room_counts.join("/")}室` : "";
      const areaStr =
        c.min_area || c.max_area
          ? `${c.min_area || 0}-${c.max_area || "∞"}㎡`
          : SEGMENT_LABELS[c.property_segment] || "全部";
      const srcBadges = renderSnapshotSourceBadges(s, true);

      return `<div role="button" tabindex="0" class="watch-item ${active} ${paused}" data-cid="${c.id}">
        <div class="watch-top">
          <span class="watch-name">${escapeHtml(c.display_name)}</span>
          <div class="watch-top-right">
            <button type="button" class="inline-map-pin-btn watch-map-btn" data-watch-map-cid="${c.id}" title="在城市地图中定位此小区" aria-label="在城市地图中定位">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <path d="M8 14s4.2-3.6 4.2-7.1a4.2 4.2 0 1 0-8.4 0C3.8 10.4 8 14 8 14Z" />
                <circle cx="8" cy="6.8" r="1.5" />
              </svg>
            </button>
            <span class="watch-yield tabular ${yCls}">${yieldLabel}</span>
          </div>
        </div>
        <div class="watch-loc">
          <span>${escapeHtml(c.district || c.city)} · ${escapeHtml(areaStr)}${escapeHtml(roomStr)}</span>
          <span class="watch-net-tag tabular">${netStr}</span>
        </div>
        <div class="watch-bottom">
          <div class="watch-bottom-meta">
            <span class="tabular">${priceLine}</span>
            ${srcBadges}
          </div>
          ${renderSparklineSvg(it.history_points)}
        </div>
      </div>`;
    })
    .join("");

  container.querySelectorAll(".watch-item").forEach((el) => {
    el.addEventListener("click", () => {
      const cid = Number(el.dataset.cid);
      if (state.viewMode === "map") {
        openCommunityOnMap(cid);
      } else {
        selectCommunity(cid);
      }
    });
    el.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter" || ev.key === " ") {
        ev.preventDefault();
        const cid = Number(el.dataset.cid);
        if (state.viewMode === "map") openCommunityOnMap(cid);
        else selectCommunity(cid);
      }
    });
  });
  container.querySelectorAll("[data-watch-map-cid]").forEach((btn) => {
    btn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      openCommunityOnMap(Number(btn.dataset.watchMapCid));
    });
  });
}

function applyLiveNetPreview() {
  const item = getSelectedItem();
  const s = item && item.latest;
  if (!s) return;
  const saleBasis = s.sale_unit_median || s.fang_benchmark_price;
  const res = computeNetYieldPreview(
    saleBasis,
    s.rent_unit_median,
    $("npDiscount").value,
    $("npVacancy").value,
    $("npHolding").value,
    $("npTxCost").value
  );
  if (!res) return;
  $("mNetYield").textContent = fmt(res.netYield, 2, "%");
  $("mNetYield").dataset.numVal = String(res.netYield);
  $("mNetSub").innerHTML = `净回本 ${fmt(res.netPayback, 1, " 年")} · <span style="white-space:nowrap">综合成本 ${fmt(res.effSale, 0, "元/㎡")}</span>`;
  renderRuler(s.annual_yield_pct, res.netYield, s.price_to_monthly_rent);
  renderNetWaterfall();
  renderLeveragePreview();
}

function renderListingsAudit() {
  const tab = state.auditTab;
  $("auditListingsView").classList.toggle("hidden", tab === "benchmark");
  $("auditBenchmarkView").classList.toggle("hidden", tab !== "benchmark");
  $("chkExcludedWrap").classList.toggle("hidden", tab === "benchmark");

  if (tab === "benchmark") {
    renderBenchmarkTab();
    return;
  }

  const filtered = (state.selectedListings || []).filter((r) => r.listing_type === tab);
  renderScatterChart(filtered, tab);

  const thead = $("listingsThead");
  const tbody = $("listingsTbody");
  const metaMap = (state.selectedInsights && state.selectedInsights.dynamics && state.selectedInsights.dynamics.listing_meta) || {};

  if (tab === "sale") {
    thead.innerHTML = `<tr>
      <th>房源标题（点击查看原页）</th>
      <th>来源</th>
      <th>户型</th>
      <th class="num-col">面积</th>
      <th class="num-col">总价 / 调价</th>
      <th class="num-col">单价 / 折价</th>
      <th class="num-col">单套净回报</th>
      <th class="num-col">在架</th>
      <th>状态</th>
    </tr>`;
  } else {
    thead.innerHTML = `<tr>
      <th>房源标题（点击查看原页）</th>
      <th>来源</th>
      <th>方式 / 户型</th>
      <th class="num-col">面积</th>
      <th class="num-col">月租金 / 调价</th>
      <th class="num-col">单位月租</th>
      <th class="num-col">在架</th>
      <th>状态</th>
    </tr>`;
  }

  if (!filtered.length) {
    tbody.innerHTML = `<tr><td colspan="${tab === "sale" ? 9 : 8}" class="empty-hint">暂无${tab === "sale" ? "在售二手房" : "整租房源"}样本</td></tr>`;
    return;
  }

  tbody.innerHTML = filtered
    .map((r) => {
      const trCls = r.excluded_reason ? "row-excluded" : r.is_outlier ? "row-outlier" : "";
      const dm = metaMap[listingTrackingKey(r)] || null;
      let badge = '<span class="tag-pill tag-ok">参与统计</span>';
      if (r.excluded_reason) {
        badge = `<span class="tag-pill tag-muted">${escapeHtml(EXCLUDED_LABELS[r.excluded_reason] || r.excluded_reason)}</span>`;
      } else if (r.is_outlier) {
        badge = '<span class="tag-pill tag-warn">IQR 异常值</span>';
      } else if (dm && dm.is_bargain) {
        badge = '<span class="tag-pill tag-ok">低估笋盘</span>';
      }
      const listingUrl = normalizeListingUrl(r.url);
      const newBadge = dm && dm.is_new ? '<span class="tag-pill tag-muted" style="margin-right:4px;font-size:10px">新</span>' : "";
      const titleCell = listingUrl
        ? `${newBadge}<a class="listing-link" href="${escapeHtml(listingUrl)}" target="_blank" rel="noopener noreferrer" title="${escapeHtml(r.title)}">${escapeHtml(r.title || r.source_listing_id)}</a>`
        : `${newBadge}${escapeHtml(r.title || r.source_listing_id)}`;
      const srcBadge = renderSourceBadge(r.source || "");
      const domTxt = dm ? `${dm.days_on_market}天` : "—";
      const chgBadge =
        dm && dm.price_change_pct != null && Math.abs(dm.price_change_pct) >= 0.5
          ? `<div class="listing-sub-chg ${dm.price_change_pct < 0 ? "is-cut" : "is-hike"}">${dm.price_change_pct < 0 ? "↓" : "↑"} ${fmt(Math.abs(dm.price_change_pct), 1, "%")}</div>`
          : "";

      if (tab === "sale") {
        const discPart =
          dm && dm.discount_vs_median_pct != null && Math.abs(dm.discount_vs_median_pct) >= 1
            ? `<div class="listing-sub-chg ${dm.discount_vs_median_pct > 0 ? "is-cut" : ""}">${dm.discount_vs_median_pct > 0 ? `较中位-${fmt(dm.discount_vs_median_pct, 1, "%")}` : `较中位+${fmt(-dm.discount_vs_median_pct, 1, "%")}`}</div>`
            : "";
        return `<tr class="${trCls}">
          <td>${titleCell}</td>
          <td>${srcBadge}</td>
          <td>${escapeHtml(r.rooms || "—")}</td>
          <td class="num-col">${fmt(r.area_sqm, 1, "㎡")}</td>
          <td class="num-col">${fmt(r.total_price_wan, 1, "万")}${chgBadge}</td>
          <td class="num-col"><strong>${fmt(r.unit_price_sqm, 0, "元/㎡")}</strong>${discPart}</td>
          <td class="num-col" style="color:var(--river);font-weight:600">${dm ? fmt(dm.listing_net_yield_pct, 2, "%") : "—"}</td>
          <td class="num-col tabular" style="color:var(--ink-secondary)">${domTxt}</td>
          <td>${badge}</td>
        </tr>`;
      }
      return `<tr class="${trCls}">
        <td>${titleCell}</td>
        <td>${srcBadge}</td>
        <td>${escapeHtml([r.rent_mode, r.rooms].filter(Boolean).join(" · ") || "—")}</td>
        <td class="num-col">${fmt(r.area_sqm, 1, "㎡")}</td>
        <td class="num-col">${fmt(r.monthly_rent, 0, "元/月")}${chgBadge}</td>
        <td class="num-col"><strong>${fmt(r.rent_per_sqm_month, 2, "元/㎡·月")}</strong></td>
        <td class="num-col tabular" style="color:var(--ink-secondary)">${domTxt}</td>
        <td>${badge}</td>
      </tr>`;
    })
    .join("");
}

function renderBenchmarkTab() {
  const item = getSelectedItem();
  const c = item && item.community;
  const snap = item && item.latest;
  const grid = $("benchmarkGrid");
  if (!snap || !c) {
    grid.innerHTML = '<div class="empty-hint">尚无采集基准信息</div>';
    return;
  }
  const meta = snap.source_meta || {};
  const bm = meta.benchmark || {};
  const lj = meta.lianjia || {};
  const sf = meta.sale_fetch || {};
  const rf = meta.rent_fetch || {};
  const strategyName =
    STRATEGY_LABELS[meta.source_strategy] || (c.source_preference ? STRATEGY_LABELS[c.source_preference] : "未知");
  const saleSrcTxt = sf.source_label || "未知";
  const rentSrcTxt = rf.source_label || "未知";
  const bmSrcLabel = SOURCE_LABELS[bm.source] || "";
  const ljProviderLabel = SOURCE_LABELS[lj.provider] || "链家/贝壳";

  const cards = [
    ["采集策略与实际来源", `${strategyName} · 售:${saleSrcTxt} / 租:${rentSrcTxt}`],
    [`${bmSrcLabel}小区参考均价`, snap.fang_benchmark_price ? fmt(snap.fang_benchmark_price, 0, " 元/㎡") : "—"],
    ["所在商圈挂牌均价", snap.fang_bizcircle_price ? fmt(snap.fang_bizcircle_price, 0, " 元/㎡") : "—"],
    ["去极值均值毛租售比", snap.annual_yield_trimmed_pct ? fmt(snap.annual_yield_trimmed_pct, 2, "%") : "—"],
    ["有效年净租金", snap.effective_net_rent_annual ? fmt(snap.effective_net_rent_annual, 1, " 元/㎡·年") : "—"],
    ["实际综合买入成本", snap.effective_sale_unit ? fmt(snap.effective_sale_unit, 0, " 元/㎡") : "—"],
    ["近似重复铺房已合并", `售 ${snap.sale_count_deduped || 0} 条 · 租 ${snap.rent_count_deduped || 0} 条`],
    ["二手房 P25 ~ P75", snap.sale_unit_p25 ? `${fmt(snap.sale_unit_p25, 0)} ~ ${fmt(snap.sale_unit_p75, 0)} 元/㎡` : "—"],
    ["整租 P25 ~ P75", snap.rent_unit_p25 ? `${fmt(snap.rent_unit_p25, 2)} ~ ${fmt(snap.rent_unit_p75, 2)} 元/㎡·月` : "—"],
    [`${ljProviderLabel}实时在售 / 在租`, `${snap.lj_sale_count ?? "—"} 套 / ${snap.lj_rent_count ?? "—"} 套`],
    ["建筑年代 / 总户数", [bm.build_year ? bm.build_year + "年" : "", bm.total_households].filter(Boolean).join(" · ") || "—"],
    ["产权 / 物业费", [bm.property_rights, bm.property_fee].filter(Boolean).join(" · ") || "—"],
    ["小区地址", bm.address || lj.region || "—"],
  ];
  const { mismatchNote } = snapshotSummary(snap);
  if (mismatchNote) cards.unshift(["房源筛选", mismatchNote]);

  const breakdown = meta.source_breakdown || {};
  const bKeys = Object.keys(breakdown);
  const breakdownHtml =
    bKeys.length > 0
      ? `<div class="bm-card bm-card-wide">
          <div class="bm-k">分数据源挂牌中位校核明细</div>
          <div class="bm-breakdown-rows">
            ${bKeys
              .map((k) => {
                const row = breakdown[k] || {};
                const salePart =
                  row.sale_valid > 0
                    ? `二手房 ${row.sale_valid} 套 · 中位 <strong>${fmt(row.sale_unit_median, 0, " 元/㎡")}</strong>`
                    : "二手房 0 套";
                const rentPart =
                  row.rent_valid > 0
                    ? `整租 ${row.rent_valid} 套 · 中位 <strong>${fmt(row.rent_unit_median, 2, " 元/㎡·月")}</strong>`
                    : "整租 0 套";
                return `<div class="bm-breakdown-row">
                  ${renderSourceBadge(k)}
                  <span class="tabular">${salePart}</span>
                  <span class="tabular">${rentPart}</span>
                </div>`;
              })
              .join("")}
          </div>
        </div>`
      : "";

  const saleAttempts = Array.isArray(sf.attempts) ? sf.attempts.map((a) => ({ ...a, _ch: "二手房" })) : [];
  const rentAttempts = Array.isArray(rf.attempts) ? rf.attempts.map((a) => ({ ...a, _ch: "整租" })) : [];
  const allAttempts = [...saleAttempts, ...rentAttempts];
  const fetchErrors = Array.isArray(meta.fetch_errors) ? meta.fetch_errors.filter(Boolean) : [];
  const attPill = (st) => {
    if (st === "ok") return '<span class="tag-pill tag-ok">成功</span>';
    if (st === "empty") return '<span class="tag-pill tag-muted">无匹配</span>';
    if (st === "needs_cookie") return '<span class="tag-pill tag-warn">需登录Cookie</span>';
    if (st === "blocked") return '<span class="tag-pill tag-warn">风控熔断</span>';
    if (st === "cooldown") return '<span class="tag-pill tag-warn">冷却跳过</span>';
    if (st === "budget_capped") return '<span class="tag-pill tag-muted">礼貌限额</span>';
    return '<span class="tag-pill tag-warn">请求异常</span>';
  };
  const attemptsHtml =
    allAttempts.length > 0
      ? `<div class="bm-card bm-card-wide">
          <div class="bm-k">本次采集各数据源执行追踪（单源故障自动隔离）</div>
          ${
            fetchErrors.length > 0
              ? `<div class="bm-error-note">⚠️ 局部数据源异常（不影响其余有效源统计）：${escapeHtml(fetchErrors.join("；"))}</div>`
              : ""
          }
          <div class="bm-attempt-rows">
            ${allAttempts
              .map((a) => {
                const sid = a.source || "other";
                const cntTxt = a.error
                  ? escapeHtml(a.error)
                  : `匹配 ${a.matched_valid ?? 0} / 原始 ${a.raw_count ?? 0}`;
                const latTxt = a.elapsed_ms ? `${(a.elapsed_ms / 1000).toFixed(2)}s` : "—";
                return `<div class="bm-attempt-row">
                  <span class="source-ch-pill">${escapeHtml(a._ch)}</span>
                  ${renderSourceBadge(sid)}
                  ${attPill(a.status)}
                  <span class="bm-attempt-detail tabular">${cntTxt}</span>
                  <span class="bm-attempt-lat tabular">${latTxt}</span>
                </div>`;
              })
              .join("")}
          </div>
        </div>`
      : "";

  grid.innerHTML =
    cards
      .map(
        ([k, v]) =>
          `<div class="bm-card"><div class="bm-k">${escapeHtml(k)}</div><div class="bm-v tabular">${escapeHtml(v)}</div></div>`
      )
      .join("") +
    renderRoomCohortHtml() +
    breakdownHtml +
    attemptsHtml;
}

function renderDetailHeaderAndMetrics() {
  const item = getSelectedItem();
  if (!item) {
    $("emptyState").classList.remove("hidden");
    $("detailContent").classList.add("hidden");
    return;
  }
  $("emptyState").classList.add("hidden");
  $("detailContent").classList.remove("hidden");

  const c = item.community;
  const s = item.latest;
  const d = item.deltas || {};

  $("detailName").textContent = c.display_name;
  const areaTag =
    c.min_area || c.max_area
      ? `${SEGMENT_LABELS[c.property_segment] || c.property_segment} · ${c.min_area || 0}~${c.max_area || "∞"}㎡`
      : SEGMENT_LABELS[c.property_segment] || "全部房源";
  $("detailSegment").textContent = areaTag;

  const roomTag = $("detailRoomTag");
  if (c.room_counts && c.room_counts.length) {
    roomTag.textContent = c.room_counts.map((x) => `${x}室`).join("/");
    roomTag.classList.remove("hidden");
  } else {
    roomTag.classList.add("hidden");
  }
  $("detailDedupTag").classList.toggle("hidden", !c.dedup_similar);
  const srcTag = $("detailSourceTag");
  if (srcTag) {
    const srcInfo = getSnapshotSources(s);
    const badges = renderSourceListBadges(srcInfo.all, { compact: true, maxShow: 4 });
    if (c.source_preference && badges) {
      srcTag.innerHTML = `专属 ${escapeHtml(STRATEGY_LABELS[c.source_preference] || c.source_preference)} · ${badges}`;
      srcTag.title = srcInfo.title || "当前快照实际采集数据源";
      srcTag.classList.remove("hidden");
    } else if (c.source_preference) {
      srcTag.textContent = `专属源：${STRATEGY_LABELS[c.source_preference] || c.source_preference}`;
      srcTag.title = "当前小区专属数据源偏好";
      srcTag.classList.remove("hidden");
    } else if (badges) {
      srcTag.innerHTML = `来源 ${badges}`;
      srcTag.title = srcInfo.title || "当前快照实际采集数据源";
      srcTag.classList.remove("hidden");
    } else {
      srcTag.classList.add("hidden");
    }
  }
  $("detailPausedTag").classList.toggle("hidden", Boolean(c.enabled));

  $("detailLocation").textContent = `${c.province ? c.province + " " : ""}${c.city}${c.district ? " · " + c.district : ""} · 检索词「${c.search_keyword}」${s ? " · 更新于 " + s.fetched_at : ""}`;
  $("detailNotes").textContent = c.notes || "";
  $("detailNotes").classList.toggle("hidden", !c.notes);

  $("btnToggleEnabled").textContent = c.enabled ? "暂停" : "恢复";
  $("btnExportOne").href = `/api/export?format=csv&community_id=${c.id}`;

  $("npDiscount").value = c.sale_discount_pct ?? 5;
  $("npVacancy").value = c.vacancy_months ?? 0.5;
  $("npHolding").value = c.annual_holding_cost_sqm ?? 12;
  $("npTxCost").value = c.tx_cost_pct ?? 3;

  if (s) {
    animateValue($("mYield"), s.annual_yield_pct, (v) => fmt(v, 2, "%"));
    const ratioStr = s.price_to_monthly_rent ? `1:${Math.round(s.price_to_monthly_rent)}` : "—";
    $("mYieldSub").textContent = `月租售比 ${ratioStr} · 静态回本 ${fmt(s.payback_years, 1, " 年")}`;

    animateValue($("mNetYield"), s.net_annual_yield_pct, (v) => fmt(v, 2, "%"));
    $("mNetSub").innerHTML = `净回本 ${fmt(s.net_payback_years, 1, " 年")} · <span style="white-space:nowrap">综合成本 ${fmt(s.effective_sale_unit, 0, "元/㎡")}</span>`;

    const srcInfo = getSnapshotSources(s);
    const sameChannelSource =
      srcInfo.sale.length === srcInfo.rent.length &&
      srcInfo.sale.every((id, idx) => id === srcInfo.rent[idx]);
    const saleSrcBadges = sameChannelSource
      ? ""
      : renderSourceListBadges(srcInfo.sale, { compact: true, maxShow: 3 });
    const rentSrcBadges = sameChannelSource
      ? ""
      : renderSourceListBadges(srcInfo.rent, { compact: true, maxShow: 3 });

    animateValue(
      $("mSaleUnit"),
      s.sale_unit_median,
      (v) => `${fmt(v, 0)}<span class="metric-unit">元/㎡</span>`
    );
    const sDedup = s.sale_count_deduped ? ` · <span style="white-space:nowrap">去重 ${s.sale_count_deduped}</span>` : "";
    const sSrcPart = saleSrcBadges ? ` · ${saleSrcBadges}` : "";
    $("mSaleSub").innerHTML = `总价 ${fmt(s.sale_total_median_wan, 1, "万")}（${fmt(s.sale_area_median, 0, "㎡")}）· <span style="white-space:nowrap">有效 ${s.sale_count_valid} 套</span>${sDedup}${sSrcPart}`;

    animateValue(
      $("mRentUnit"),
      s.rent_unit_median,
      (v) => `${fmt(v, 2)}<span class="metric-unit">元/㎡·月</span>`
    );
    const rDedup = s.rent_count_deduped ? ` · <span style="white-space:nowrap">去重 ${s.rent_count_deduped}</span>` : "";
    const rSrcPart = rentSrcBadges ? ` · ${rentSrcBadges}` : "";
    $("mRentSub").innerHTML = `月租 ${fmt(s.rent_monthly_median, 0, "元")}（${fmt(s.rent_area_median, 0, "㎡")}）· <span style="white-space:nowrap">有效 ${s.rent_count_valid} 套</span>${rDedup}${rSrcPart}`;

    $("tabSaleCnt").textContent = String(s.sale_count_valid);
    $("tabRentCnt").textContent = String(s.rent_count_valid);
  } else {
    $("mYield").textContent = "—";
    $("mYieldSub").textContent = "尚未采集";
    $("mNetYield").textContent = "—";
    $("mNetSub").textContent = "尚未采集";
    $("mSaleUnit").textContent = "—";
    $("mSaleSub").textContent = "等待首次采集";
    $("mRentUnit").textContent = "—";
    $("mRentSub").textContent = "等待首次采集";
    $("tabSaleCnt").textContent = "0";
    $("tabRentCnt").textContent = "0";
  }

  renderDelta("mYieldDelta", d.yield_bps, "bp");
  renderDelta("mNetYieldDelta", d.net_yield_bps, "bp");
  renderDelta("mSaleDelta", d.sale_unit_pct, "%");
  renderDelta("mRentDelta", d.rent_unit_pct, "%");
  renderRuler(s && s.annual_yield_pct, s && s.net_annual_yield_pct, s && s.price_to_monthly_rent);
  renderNetWaterfall();
  renderDetailLocationCard();
  updateTitlebarContext();
}

async function selectCommunity(cid) {
  const modeChanged = state.viewMode !== "detail";
  state.viewMode = "detail";
  state.selectedId = cid;
  state.selectedInsights = null;
  renderSidebar();
  applyViewMode(modeChanged);
  renderAssetAssessmentCard();

  try {
    const [histRes, listRes, insRes] = await Promise.all([
      api(`/api/communities/${cid}/history?days=90`),
      api(`/api/communities/${cid}/listings?include_excluded=${state.includeExcluded ? 1 : 0}`),
      api(`/api/communities/${cid}/insights`).catch(() => null),
    ]);
    if (state.selectedId !== cid) return;
    state.selectedHistory = histRes.history || [];
    state.selectedListings = listRes.listings || [];
    state.selectedInsights = insRes;
    renderTrendChart();
    renderAssetAssessmentCard();
    syncLeverageInputs(getSelectedItem());
    renderListingsAudit();
    updateAllGliders();
  } catch (err) {
    showToast(`加载明细失败：${err.message}`);
  }
}

async function refreshOverview(keepSelection = true) {
  const ov = await api("/api/overview?days=30");
  state.overview = ov;
  renderTopStatus();
  renderDistrictChips();

  if (!state.initializedView) {
    state.initializedView = true;
    state.viewMode = ov.items.length >= 2 ? "overview" : "detail";
  }

  const exists = keepSelection && ov.items.some((x) => x.community.id === state.selectedId);
  if (!exists && ov.items.length > 0) {
    state.selectedId = ov.items[0].community.id;
  } else if (!ov.items.length) {
    state.selectedId = null;
  }

  renderSidebar();
  if (state.viewMode !== "detail") {
    applyViewMode(false);
  } else if (state.selectedId) {
    await selectCommunity(state.selectedId);
  } else {
    applyViewMode(false);
  }

  if (ov.schedule) {
    lastScheduleFetchAt = Date.now();
  }
  if (ov.last_run && ov.last_run.id) {
    lastKnownSyncRunId = Math.max(lastKnownSyncRunId, Number(ov.last_run.id));
  }
  updateSyncBanner(ov.sync_state);
  syncGeocodeStateFromOverview(ov.geocode_state);
  syncCloseButtonHint(Boolean(ov.desktop_behavior && ov.desktop_behavior.close_to_tray));
  refreshMarketInsights();
}

let lastKnownSyncRunId = 0;
let lastExternalProbeAt = 0;
let lastScheduleFetchAt = 0;
let externalProbeInFlight = false;

function localTodayStr() {
  const d = new Date();
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

async function refreshScheduleStatusLive() {
  const now = Date.now();
  if (now - lastScheduleFetchAt < 8000) return;
  lastScheduleFetchAt = now;
  try {
    const sch = await api("/api/schedule");
    if (state.overview) {
      state.overview.schedule = sch;
    }
    renderSettingsHubSummaries();
  } catch {
  }
}

async function probeBackgroundSync(refreshSchedule = false) {
  const now = Date.now();
  if (externalProbeInFlight) return;
  if (!refreshSchedule && now - lastExternalProbeAt < 8000) return;
  externalProbeInFlight = true;
  lastExternalProbeAt = now;
  try {
    if (refreshSchedule) {
      refreshScheduleStatusLive();
    }
    if (state.syncPollTimer) return;
    const st = await api("/api/sync/status");
    const runId = Number((st && st.latest_run_id) || 0);
    if (st && st.running) {
      updateSyncBanner(st);
      if (state.viewMode === "settings") refreshScheduleStatusLive();
      return;
    }
    const dateRolled = Boolean(state.overview && state.overview.today && state.overview.today !== localTodayStr());
    if ((runId > 0 && lastKnownSyncRunId > 0 && runId > lastKnownSyncRunId) || dateRolled) {
      await refreshOverview(true);
    } else if (runId > lastKnownSyncRunId) {
      lastKnownSyncRunId = runId;
    }
  } catch {
  } finally {
    externalProbeInFlight = false;
  }
}

function updateSyncBanner(syncState) {
  const banner = $("syncBanner");
  const running = Boolean(syncState && syncState.running);
  banner.classList.toggle("hidden", !running);
  $("btnSyncAll").disabled = running;
  $("btnSyncOne").disabled = running;
  if (syncState && syncState.latest_run_id) {
    lastKnownSyncRunId = Math.max(lastKnownSyncRunId, Number(syncState.latest_run_id));
  }
  if (running) {
    $("syncBannerText").textContent = syncState.phase || syncState.message || "正在分平台串行采集公开房源数据…";
    renderSyncPlatformProgress(syncState);
    startSyncPolling(Number(syncState.saved_count || 0), syncState.external);
  } else if (syncState) {
    renderSyncPlatformProgress(syncState);
  }
}

function startSyncPolling(initialSaved = 0, external = false) {
  if (state.syncPollTimer) return;
  let lastSavedCount = Number(initialSaved || 0);
  state.syncPollTimer = setInterval(async () => {
    try {
      const st = await api("/api/sync/status");
      if (st && st.latest_run_id) {
        lastKnownSyncRunId = Math.max(lastKnownSyncRunId, Number(st.latest_run_id));
      }
      if (!st.running) {
        clearInterval(state.syncPollTimer);
        state.syncPollTimer = null;
        $("syncBanner").classList.add("hidden");
        $("btnSyncAll").disabled = false;
        $("btnSyncOne").disabled = false;
        renderSyncPlatformProgress(st);
        await refreshOverview(true);
        showToast(external ? "后台采集已结束" : syncCompletionMessage(st));
      } else {
        $("syncBannerText").textContent = st.phase || st.message || "正在分平台串行采集公开房源数据…";
        renderSyncPlatformProgress(st);
        const curSaved = Number(st.saved_count || 0);
        if (curSaved > lastSavedCount) {
          lastSavedCount = curSaved;
          const hasOpenModal = anyModalOpen();
          const editingNetLab = state.viewMode === "detail" && state.detailTab === "netlab";
          if (!hasOpenModal && !editingNetLab) {
            refreshOverview(true).catch(() => {});
          }
        }
      }
    } catch {
      clearInterval(state.syncPollTimer);
      state.syncPollTimer = null;
    }
  }, 1800);
}

function readRoomChips(containerId) {
  return Array.from($(containerId).querySelectorAll("input[type=checkbox]:checked")).map((el) =>
    Number(el.value)
  );
}

function setRoomChips(containerId, vals) {
  const set = new Set((vals || []).map(Number));
  $(containerId)
    .querySelectorAll("input[type=checkbox]")
    .forEach((el) => {
      el.checked = set.has(Number(el.value));
    });
}

async function loadCityDatalist(q = "") {
  try {
    const res = await api(`/api/cities?q=${encodeURIComponent(q)}&limit=50`);
    $("cityDatalist").innerHTML = (res.cities || [])
      .map((c) => `<option value="${escapeHtml(c.name)}">${escapeHtml(c.province)} · ${escapeHtml(c.name)}</option>`)
      .join("");
  } catch (err) {
    console.warn("[home-viewer] loadCityDatalist failed:", err);
  }
}

async function handleLiveSearch() {
  const city = $("addCity").value.trim();
  const keyword = $("addSearchInput").value.trim();
  const sourceFilter = ($("addSearchSource") && $("addSearchSource").value) || "auto";
  const box = $("liveSearchResults");
  $("addFormError").textContent = "";
  if (!city || !keyword) {
    $("addFormError").textContent = "请先填写城市和小区关键词";
    return;
  }
  box.classList.remove("hidden");
  box.innerHTML = '<div class="empty-hint">正在从已启用的公开房产平台检索匹配小区…</div>';

  try {
    const res = await api(
      `/api/search?city=${encodeURIComponent(city)}&keyword=${encodeURIComponent(keyword)}&source=${encodeURIComponent(sourceFilter)}`
    );
    const cands = res.candidates || [];
    if (!cands.length) {
      box.innerHTML = `<div class="empty-hint">未检索到精确楼盘名，仍可直接使用关键词「${escapeHtml(res.suggested_search_keyword || keyword)}」保存监控。</div>`;
      $("fDisplayName").value = $("fDisplayName").value || keyword;
      $("fSearchKeyword").value = res.suggested_search_keyword || keyword;
      return;
    }

    const lj = res.lianjia_hint;
    const ljProvider = lj ? SOURCE_LABELS[lj.provider] || "链家/贝壳" : "链家";
    const queriedNames = (res.sources_queried || []).map((id) => SOURCE_LABELS[id] || id).join(" · ");
    const ljBanner = lj
      ? `<div class="cand-item" style="background:var(--accent-soft);cursor:default"><span class="cand-meta">${escapeHtml(ljProvider)}实时体量参照：${escapeHtml(lj.title)}（在售 ${lj.sale_count ?? "—"} 套 · 在租 ${lj.rent_count ?? "—"} 套）${queriedNames ? " · 检索源：" + escapeHtml(queriedNames) : ""}</span></div>`
      : queriedNames
        ? `<div class="cand-item" style="background:var(--glass-control-bg);cursor:default"><span class="cand-meta">已查询数据源：${escapeHtml(queriedNames)}（共命中 ${cands.length} 条）</span></div>`
        : "";

    box.innerHTML =
      ljBanner +
      cands
        .map(
          (c, idx) => `<button type="button" class="cand-item" data-cidx="${idx}">
          <div>
            <div class="cand-name">${escapeHtml(c.name)} ${renderSourceBadge(c.source || "")}</div>
            <div class="cand-meta">${escapeHtml([c.district, c.bizcircle, c.property_type, c.build_year ? c.build_year + "年" : "", c.esf_hint].filter(Boolean).join(" · "))}</div>
          </div>
          <div class="cand-price tabular">${c.benchmark_price_sqm ? fmt(c.benchmark_price_sqm, 0, "元/㎡") : "点击填入"}</div>
        </button>`
        )
        .join("");

    box.querySelectorAll("button.cand-item").forEach((btn) => {
      btn.addEventListener("click", () => {
        const c = cands[Number(btn.dataset.cidx)];
        const fields = candidateSearchFields(c);
        $("fDisplayName").value = c.name;
        $("fDistrict").value = c.district || "";
        $("fSearchKeyword").value = fields.search_keyword;
        $("fMatchKeywords").value = c.name;
        $("fNewcode").value = fields.fang_newcode;
        showToast(`已填入「${c.name}」（来源：${c.source_label || SOURCE_LABELS[c.source] || "未知"}）`);
      });
    });
  } catch (err) {
    box.innerHTML = `<div class="empty-hint" style="color:var(--warn)">${escapeHtml(err.message)}</div>`;
  }
}

async function triggerDistrictSync(district) {
  if (!district) return;
  try {
    const res = await api("/api/sync", {
      method: "POST",
      body: JSON.stringify({ district, force: true }),
    });
    updateSyncBanner(res.sync_state);
    showToast(`已启动「${district}」小区实时采集`);
  } catch (err) {
    showToast(`启动采集失败：${err.message}`);
  }
}

function updateExpandSubmitLabel() {
  const btn = $("btnSubmitExpand");
  if (!btn) return;
  const checked = document.querySelectorAll("#expResultsBox input.exp-chk:checked").length;
  btn.disabled = checked === 0;
  btn.textContent = checked > 0 ? `批量加入所选 ${checked} 个小区` : "批量加入所选小区";
}

async function handleFetchDistrictHot() {
  const city = ($("expCity").value || "福州").trim();
  const district = ($("expDistrict").value || "").trim();
  const limit = Number($("expLimit").value || 20);
  const box = $("expResultsBox");
  const sumBar = $("expSummaryBar");
  $("expFormError").textContent = "";
  if (!city || !district) {
    $("expFormError").textContent = "请先输入城市和目标区域名称";
    return;
  }
  const fetchBtn = $("btnFetchDistrictHot");
  fetchBtn.disabled = true;
  fetchBtn.textContent = "正在拉取榜单…";
  box.innerHTML = `<div class="empty-hint">正在从公开房产平台分页拉取「${escapeHtml(city)} · ${escapeHtml(district)}」热门前 ${limit} 楼盘…</div>`;
  sumBar.classList.add("hidden");

  try {
    const res = await api(
      `/api/districts/hot?city=${encodeURIComponent(city)}&district=${encodeURIComponent(district)}&limit=${limit}`
    );
    const cands = res.candidates || [];
    state.expandCandidates = cands;
    if (!cands.length) {
      box.innerHTML = `<div class="empty-hint">未检索到「${escapeHtml(district)}」的公开楼盘榜单，可尝试调整区县名或使用「批量粘贴导入」。</div>`;
      updateExpandSubmitLabel();
      return;
    }

    sumBar.classList.remove("hidden");
    $("expSummaryText").textContent = `共拉取 ${res.total_found} 个活跃楼盘：已在监控 ${res.already_count} 个，可新增 ${res.new_count} 个`;

    box.innerHTML = `<table class="data-table">
      <thead>
        <tr>
          <th style="width:36px">选</th>
          <th class="num-col" style="width:40px">#</th>
          <th>楼盘名称</th>
          <th>商圈 / 年代</th>
          <th class="num-col">参考均价</th>
          <th class="num-col">活跃挂牌</th>
          <th style="width:82px">状态</th>
        </tr>
      </thead>
      <tbody>
        ${cands
          .map((c, idx) => {
            const dis = c.already_monitored;
            const meta = [c.bizcircle, c.build_year ? `${c.build_year}年` : ""].filter(Boolean).join(" · ") || "—";
            return `<tr class="${dis ? "exp-row-monitored" : ""}">
              <td><input type="checkbox" class="exp-chk" data-eidx="${idx}" ${dis ? "disabled" : "checked"} /></td>
              <td class="num-col" style="color:var(--ink-muted)">${c.rank}</td>
              <td><strong>${escapeHtml(c.name)}</strong></td>
              <td style="color:var(--ink-secondary)">${escapeHtml(meta)}</td>
              <td class="num-col tabular">${c.benchmark_price_sqm ? fmt(c.benchmark_price_sqm, 0, " 元/㎡") : "—"}</td>
              <td class="num-col tabular">${escapeHtml(c.esf_hint || (c.esf_count ? `${c.esf_count}套` : "—"))}</td>
              <td>${dis ? '<span class="tag-pill tag-muted">已监控</span>' : '<span class="tag-pill tag-ok">待新增</span>'}</td>
            </tr>`;
          })
          .join("")}
      </tbody>
    </table>`;

    box.querySelectorAll("input.exp-chk").forEach((chk) => {
      chk.addEventListener("change", updateExpandSubmitLabel);
    });
    updateExpandSubmitLabel();
  } catch (err) {
    $("expFormError").textContent = err.message;
    box.innerHTML = `<div class="empty-hint" style="color:var(--warn)">拉取失败：${escapeHtml(err.message)}</div>`;
  } finally {
    fetchBtn.disabled = false;
    fetchBtn.textContent = "拉取该区热门楼盘";
  }
}

async function handleSubmitExpand() {
  const city = ($("expCity").value || "福州").trim();
  const district = ($("expDistrict").value || "").trim();
  const segment = $("expSegment").value || "all";
  const syncNow = $("expSyncNow").checked;
  const chks = Array.from(document.querySelectorAll("#expResultsBox input.exp-chk:checked"));
  if (!chks.length) return;

  const items = chks.map((el) => {
    const c = state.expandCandidates[Number(el.dataset.eidx)];
    const notes = [c.bizcircle, c.build_year ? `${c.build_year}年` : ""].filter(Boolean).join(" · ");
    return {
      display_name: c.name,
      district: district || c.district || "",
      ...candidateSearchFields(c),
      property_segment: segment,
      notes,
    };
  });

  const btn = $("btnSubmitExpand");
  btn.disabled = true;
  btn.textContent = "正在批量入库…";
  $("expFormError").textContent = "";
  try {
    const res = await api("/api/communities/batch", {
      method: "POST",
      body: JSON.stringify({
        city,
        district,
        property_segment: segment,
        sync_now: syncNow,
        items,
      }),
    });
    closeModal("addModal");
    await refreshOverview(true);
    if (res.sync_started) {
      updateSyncBanner(res.sync_state || { running: true, message: `正在采集新增的 ${res.added_count} 个小区…` });
      showToast(`已新增 ${res.added_count} 个「${district}」小区（跳过 ${res.skipped_count} 个重复），正在后台采集今日数据`);
    } else {
      showToast(`已新增 ${res.added_count} 个小区（跳过 ${res.skipped_count} 个重复），当前共监控 ${res.total_watchlist} 项`);
    }
  } catch (err) {
    $("expFormError").textContent = err.message;
  } finally {
    updateExpandSubmitLabel();
  }
}

async function handleSubmitPaste() {
  const city = ($("pasteCity").value || "福州").trim();
  const district = ($("pasteDistrict").value || "").trim();
  const segment = $("pasteSegment").value || "all";
  const syncNow = $("pasteSyncNow").checked;
  const rawText = $("pasteNames").value || "";
  const names = rawText
    .split(/[\r\n,，、;；]+/)
    .map((s) => s.trim())
    .filter(Boolean);

  $("pasteFormError").textContent = "";
  if (!names.length) {
    $("pasteFormError").textContent = "请至少输入一个小区名称";
    return;
  }

  const btn = $("btnSubmitPaste");
  const resBox = $("pasteResultBox");
  btn.disabled = true;
  btn.textContent = `正在匹配并导入 ${names.length} 项…`;
  resBox.classList.add("hidden");

  try {
    const items = names.map((name) => ({
      display_name: name,
      district,
      search_keyword: name,
      fang_newcode: "",
      property_segment: segment,
      notes: "",
    }));
    const res = await api("/api/communities/batch", {
      method: "POST",
      body: JSON.stringify({
        city,
        district,
        property_segment: segment,
        sync_now: syncNow,
        items,
      }),
    });
    await refreshOverview(true);
    if (res.sync_started) {
      updateSyncBanner(res.sync_state || { running: true, message: `正在采集新导入的 ${res.added_count} 个小区…` });
    }
    const skipNames = (res.skipped || []).map((x) => x.name).join("、");
    const failNames = (res.failed || []).map((x) => `${x.name}(${x.error})`).join("；");
    resBox.innerHTML =
      `<strong>导入完成：</strong>成功新增 <strong>${res.added_count}</strong> 个，跳过重复 ${res.skipped_count} 个${res.failed_count ? `，失败 ${res.failed_count} 个` : ""}。当前共监控 ${res.total_watchlist} 项。` +
      (skipNames ? `<br/>已跳过：${escapeHtml(skipNames)}` : "") +
      (failNames ? `<br/>失败项：${escapeHtml(failNames)}` : "");
    resBox.classList.remove("hidden");
    if (res.added_count > 0) {
      $("pasteNames").value = "";
      showToast(`批量导入成功：新增 ${res.added_count} 个小区${res.sync_started ? "，已启动后台采集" : ""}`);
    }
  } catch (err) {
    $("pasteFormError").textContent = err.message;
  } finally {
    btn.disabled = false;
    btn.textContent = "自动匹配并批量导入";
  }
}

async function openScheduleModal() {
  openModal("scheduleModal");
  $("scheduleStatusBox").textContent = "正在读取 Windows 计划任务状态…";
  try {
    const st = await api("/api/schedule");
    const installed = st.installed;
    $("schTime").value = st.schedule_time || "09:30";
    $("scheduleStatusBox").innerHTML = `
      <div><strong>任务状态：</strong>${installed ? `<span class="tag-pill tag-ok">已启用 (${escapeHtml(st.state)})</span>` : '<span class="tag-pill tag-warn">尚未安装</span>'} · 任务名 <code>${escapeHtml(st.task_name)}</code></div>
      <div><strong>执行方式：</strong><code>home-viewer.exe --sync-silent</code> 原生 Rust 无窗口静默运行（零 Python，支持休眠补跑 + 开机幂等补采）</div>
      <div><strong>下次计划运行：</strong>${escapeHtml(st.next_run_time || "—")} &nbsp;|&nbsp; <strong>上次运行：</strong>${escapeHtml(st.last_run_time || "—")}</div>
    `;
    $("scheduleLogBox").textContent = st.recent_logs || "暂无后台运行日志";

    const runStatusLabel = (status) => {
      if (status === "ok") return "完成";
      if (status === "partial") return "部分完成";
      if (status === "running") return "进行中";
      if (status === "interrupted") return "已中断";
      if (status === "failed") return "失败";
      return status || "未知";
    };
    const runs = (state.overview && state.overview.recent_runs) || [];
    $("recentRunsTbody").innerHTML = runs.length
      ? runs
          .map(
            (r) => `<tr>
          <td class="tabular">#${r.id}</td>
          <td>${escapeHtml(r.trigger_type)}</td>
          <td class="tabular">${escapeHtml(r.started_at)}</td>
          <td class="tabular">${escapeHtml(r.finished_at || (r.status === "running" ? "进行中" : "—"))}</td>
          <td class="tabular">${r.succeeded} / ${r.total_communities}</td>
          <td><span class="tag-pill ${r.status === "ok" ? "tag-ok" : "tag-warn"}">${escapeHtml(runStatusLabel(r.status))}</span></td>
        </tr>`
          )
          .join("")
      : '<tr><td colspan="6" class="empty-hint">尚无运行记录</td></tr>';
  } catch (err) {
    $("scheduleStatusBox").textContent = `状态读取失败：${err.message}`;
  }
}

function openEditModal() {
  const item = getSelectedItem();
  if (!item) return;
  const c = item.community;
  $("eId").value = String(c.id);
  $("eDisplayName").value = c.display_name;
  $("eDistrict").value = c.district || "";
  $("eSearchKeyword").value = c.search_keyword || "";
  $("eMatchKeywords").value = (c.match_keywords || []).join(", ");
  $("eExcludeKeywords").value = (c.exclude_keywords || []).join(", ");
  $("eSegment").value = c.property_segment || "all";
  $("eMinArea").value = c.min_area ?? "";
  $("eMaxArea").value = c.max_area ?? "";
  setRoomChips("eRoomChips", c.room_counts);
  $("eTitleInclude").value = (c.title_include_keywords || []).join(", ");
  $("eTitleExclude").value = (c.title_exclude_keywords || []).join(", ");
  $("eDedupSimilar").checked = Boolean(c.dedup_similar);
  $("eNewcode").value = c.fang_newcode || "";
  if ($("eSourcePref")) $("eSourcePref").value = c.source_preference || "";
  $("eNotes").value = c.notes || "";
  $("editFormError").textContent = "";
  openModal("editModal");
}

function updateSettingsIndicators() {
  const showDot = isUpdateAvailableState(state.updateStatus);
  if ($("settingsUpdateDot")) $("settingsUpdateDot").classList.toggle("hidden", !showDot);
  const btn = $("btnOpenSettings");
  if (btn) {
    const latest = state.updateStatus && state.updateStatus.latest_version;
    btn.title = showDot && latest
      ? `设置 · 发现新版本 v${latest} (Ctrl+,)`
      : "设置与版本检查更新 (Ctrl+,)";
  }
}

function syncSettingsAppearanceUI() {
  const { mode, palette, resolved } = getThemeState();
  document.querySelectorAll("#settingsThemeModeList .settings-radio-row").forEach((row) => {
    const active = row.dataset.setTmode === mode;
    row.classList.toggle("is-selected", active);
    row.setAttribute("aria-checked", String(active));
  });
  if ($("settingsResolvedThemeText")) {
    const pal = findPalette(palette);
    $("settingsResolvedThemeText").textContent = `当前实际使用：${resolved === "dark" ? "深色主题" : "浅色主题"} · ${pal.name}`;
  }
  const chipsBox = $("settingsPaletteChips");
  if (chipsBox) {
    chipsBox.innerHTML = THEME_PALETTES.map((p) => {
      const sw = resolved === "dark" ? p.darkSwatches : p.lightSwatches;
      const active = p.id === palette;
      return `<button type="button" class="settings-pal-chip ${active ? "is-selected" : ""}" role="radio" aria-checked="${active}" data-set-pal="${p.id}">
        <span class="pal-dots" aria-hidden="true"><i style="background:${sw[0]}"></i><i style="background:${sw[1]}"></i></span>
        <span>${escapeHtml(p.short)}</span>
      </button>`;
    }).join("");
    chipsBox.querySelectorAll("[data-set-pal]").forEach((btn) => {
      btn.addEventListener("click", () => {
        applyTheme(getThemeState().mode, btn.dataset.setPal, { animate: true, notify: true });
      });
    });
  }
}

function renderSettingsHubSummaries() {
  const ov = state.overview;
  if ($("setSchSummary") && ov && ov.schedule) {
    const sch = ov.schedule;
    if (sch.installed && sch.state === "Running") {
      $("setSchSummary").textContent =
        `每日 ${sch.schedule_time || "09:30"} 无感自动采集运行中（本次启动：${sch.last_run_time || "刚刚"}）`;
    } else if (sch.installed && sch.state !== "Disabled") {
      $("setSchSummary").textContent =
        `每日 ${sch.schedule_time || "09:30"} 无感自动采集已启用（上次：${sch.last_run_time || "—"}）`;
    } else {
      $("setSchSummary").textContent = "尚未安装 Windows 每日定时计划任务（点击一键启用）";
    }
  }
  const closeToTray = Boolean(ov && ov.desktop_behavior && ov.desktop_behavior.close_to_tray);
  const chk = $("chkCloseToTray");
  if (chk) chk.checked = closeToTray;
  const hideBtn = $("btnHideToTrayNow");
  if (hideBtn) hideBtn.classList.toggle("hidden", !(isTauriApp() && closeToTray));
  const trayDesc = $("setTraySummary");
  if (trayDesc) {
    if (!isTauriApp()) {
      trayDesc.textContent = closeToTray
        ? "已设为关闭时缩入系统托盘（桌面客户端模式生效，浏览器预览下仅保存偏好）"
        : "开启后在桌面客户端关闭窗口将缩入系统托盘后台运行，不在桌面与任务栏显示（当前为浏览器预览模式）";
    } else if (closeToTray) {
      trayDesc.textContent =
        "已开启：点击关闭按钮将隐藏窗口并从任务栏移除，仅保留系统托盘图标；点击托盘恢复，右键托盘可完全退出";
    } else {
      trayDesc.textContent =
        "开启后点击关闭按钮将缩入系统托盘后台运行，不在桌面与任务栏显示；点击托盘图标恢复窗口，右键托盘可完全退出";
    }
  }
  syncCloseButtonHint(closeToTray);
}

async function handleToggleCloseToTray(ev) {
  const chk = ev.currentTarget;
  const nextVal = Boolean(chk.checked);
  chk.disabled = true;
  try {
    const res = await api("/api/desktop/behavior", {
      method: "POST",
      body: JSON.stringify({ close_to_tray: nextVal }),
    });
    const enabled = Boolean(res && res.close_to_tray);
    if (state.overview) {
      state.overview.desktop_behavior = { close_to_tray: enabled };
    }
    renderSettingsHubSummaries();
    showToast(
      enabled
        ? "已开启系统托盘模式：关闭窗口后将缩入系统托盘，不在桌面与任务栏显示"
        : "已关闭系统托盘模式：点击关闭按钮将直接退出应用"
    );
  } catch (err) {
    chk.checked = !nextVal;
    showToast(`保存系统托盘设置失败：${err.message}`);
  } finally {
    chk.disabled = false;
  }
}

function renderSettingsAboutInfo(st) {
  const info = (st && st.app_info) || {};
  if ($("aboutDbPath") && info.db_path) $("aboutDbPath").textContent = info.db_path;
  if ($("aboutLogDir") && info.log_dir) $("aboutLogDir").textContent = info.log_dir;
  if ($("aboutRuntime")) {
    $("aboutRuntime").textContent = isTauriApp()
      ? `Tauri v2 原生桌面 · Rust (${(st && st.platform) || "windows-x64"})`
      : `Rust 内置 HTTP 预览 · Web 模式 (${(st && st.platform) || "windows-x64"})`;
  }
}

function renderAppUpdateCard() {
  updateSettingsIndicators();
  const st = state.updateStatus;
  const op = state.updateOperation;
  const curVer = (st && st.current_version) || APP_VERSION_FALLBACK;
  const updState = (st && st.state) || "idle";
  const hasNew = Boolean(st && st.latest_version && st.latest_version !== st.current_version);
  const available = isUpdateAvailableState(st);
  const backendBusy = ["checking", "downloading", "installing", "restarting"].includes(updState);
  const busy = op !== null || backendBusy;
  const showProgress = updState === "downloading" || op === "downloading";
  const installReady = updState === "downloaded" || (updState === "error" && Boolean(st && st.downloaded));
  const canDownload = Boolean(
    st &&
      st.can_install &&
      (updState === "available" ||
        (updState === "error" && hasNew && st.platform_supported && !st.downloaded))
  );
  const canInstall = Boolean(st && st.can_install && installReady);

  if ($("settingsVersionChip")) $("settingsVersionChip").textContent = `v${curVer}`;
  if ($("updCurrentVer")) $("updCurrentVer").textContent = `v${curVer}`;
  if ($("updLatestVer")) {
    $("updLatestVer").textContent = st && st.latest_version ? `v${st.latest_version}` : "—";
  }
  if ($("updPlatform")) {
    $("updPlatform").textContent = (st && st.platform) || "windows-x64";
  }
  if ($("updCheckedAtText")) {
    $("updCheckedAtText").textContent =
      st && st.checked_at
        ? `最近检查：${String(st.checked_at).replace("T", " ").slice(0, 19)}${st.asset_name ? " · " + st.asset_name : ""}`
        : "启动后将自动检查 GitHub Releases 最新版本";
  }

  const badge = $("updStateBadge");
  if (badge) {
    badge.textContent = UPDATE_STATE_LABELS[updState] || updState;
    badge.className =
      updState === "error"
        ? "tag-pill tag-warn"
        : available
          ? "tag-pill tag-warn"
          : updState === "up_to_date"
            ? "tag-pill tag-ok"
            : "tag-pill tag-muted";
  }

  const progWrap = $("updProgressWrap");
  if (progWrap) {
    progWrap.classList.toggle("hidden", !showProgress);
    if (showProgress) {
      let pct = 0;
      if (st && st.total_bytes && st.total_bytes > 0) {
        pct = Math.min(100, Math.max(0, (st.downloaded_bytes / st.total_bytes) * 100));
      } else if (st && st.download_progress != null) {
        pct = Math.min(100, Math.max(0, Number(st.download_progress)));
      }
      const dlTxt = formatBytes((st && st.downloaded_bytes) || 0);
      const totTxt = st && st.total_bytes ? ` / ${formatBytes(st.total_bytes)}` : "";
      if ($("updProgressText")) $("updProgressText").textContent = `${dlTxt}${totTxt} · ${Math.round(pct)}%`;
      if ($("updProgressFill")) $("updProgressFill").style.width = `${pct.toFixed(1)}%`;
      if ($("updProgressBar")) $("updProgressBar").setAttribute("aria-valuenow", String(Math.round(pct)));
    }
  }

  const notesBox = $("updNotesBox");
  if (notesBox) {
    if (st && st.notes && available) {
      notesBox.textContent = st.notes.slice(0, 900);
      notesBox.classList.remove("hidden");
    } else {
      notesBox.classList.add("hidden");
    }
  }

  const msgBox = $("updMessageBox");
  if (msgBox) {
    if (st && st.error) {
      msgBox.className = "upd-msg-box is-err";
      msgBox.textContent = st.error;
    } else if (st && st.reason) {
      msgBox.className = "upd-msg-box";
      msgBox.textContent = st.reason;
    } else {
      msgBox.className = "upd-msg-box hidden";
      msgBox.textContent = "";
    }
  }

  const checkBtn = $("btnCheckUpdate");
  const checkIcon = $("updCheckIcon");
  const checkTxt = $("btnCheckUpdateText");
  if (checkBtn) checkBtn.disabled = busy;
  if (checkIcon) checkIcon.classList.toggle("is-spinning", op === "checking" || updState === "checking");
  if (checkTxt) checkTxt.textContent = op === "checking" || updState === "checking" ? "检查中…" : "检查更新";

  const dlBtn = $("btnDownloadUpdate");
  if (dlBtn) {
    dlBtn.classList.toggle("hidden", !canDownload);
    dlBtn.disabled = busy;
    dlBtn.textContent = updState === "error" ? "重试下载" : "下载更新";
  }

  const instBtn = $("btnInstallUpdate");
  if (instBtn) {
    instBtn.classList.toggle("hidden", !canInstall);
    instBtn.disabled = busy;
    instBtn.textContent = updState === "error" ? "重试安装" : "安装并重启";
  }

  const relBtn = $("btnOpenReleasePage");
  if (relBtn) {
    relBtn.textContent = available && !(st && st.can_install) ? "打开 Release 下载页 ↗" : "查看发布页 ↗";
  }
  renderSettingsAboutInfo(st);
}

async function refreshMapTileCacheStats(silent = true) {
  const el = $("setTileCacheSummary");
  if (!el) return;
  try {
    const st = await api("/api/geo/tile-cache");
    const cnt = Number(st.tile_count || 0);
    const sz = formatBytes(st.total_bytes || 0);
    const streetCnt = Number(st.by_layer?.street?.count || 0);
    const satCnt = Number(st.by_layer?.satellite?.count || 0);
    el.textContent =
      cnt > 0
        ? `已本地缓存 ${cnt} 张瓦片（${sz}，街道 ${streetCnt} · 卫星 ${satCnt}），离线直接复用`
        : "尚未缓存瓦片：切换到「街道地图」或「卫星影像」浏览后将自动本地落盘";
    if (st.cache_dir) el.title = `缓存目录：${st.cache_dir}`;
    if ($("btnClearTileCache")) $("btnClearTileCache").disabled = cnt === 0;
  } catch (err) {
    if (!silent) showToast(`读取瓦片缓存状态失败：${err.message}`);
  }
}

async function handleClearMapTileCache() {
  const btn = $("btnClearTileCache");
  if (btn) btn.disabled = true;
  try {
    const res = await api("/api/geo/tile-cache/clear", { method: "POST", body: "{}" });
    clearRenderedMapTiles();
    await refreshMapTileCacheStats(true);
    showToast(`已清空本地地图瓦片缓存（释放 ${formatBytes(res.cleared_bytes || 0)}，共 ${res.cleared_tiles || 0} 张）`);
  } catch (err) {
    showToast(`清空瓦片缓存失败：${err.message}`);
    if (btn) btn.disabled = false;
  }
}

function renderSettingsView() {
  syncSettingsAppearanceUI();
  renderSettingsHubSummaries();
  renderAppUpdateCard();
  renderAlertSettingsForm();
  refreshMapTileCacheStats(true);
  probeBackgroundSync(true);
}

function stopUpdatePolling() {
  if (state.updatePollTimer) {
    clearInterval(state.updatePollTimer);
    state.updatePollTimer = null;
  }
}

function startUpdatePolling() {
  stopUpdatePolling();
  state.updatePollTimer = setInterval(() => {
    refreshAppUpdateStatus(true);
  }, 300);
}

async function refreshAppUpdateStatus(silent = true) {
  try {
    const st = await api("/api/app/update");
    state.updateStatus = st;
    renderAppUpdateCard();
    return st;
  } catch (err) {
    if (!silent) showToast(`读取更新状态失败：${err.message}`);
    return null;
  }
}

async function handleCheckAppUpdate(silent = false) {
  if (state.updateOperation) return null;
  state.updateOperation = "checking";
  if (state.updateStatus) {
    state.updateStatus = { ...state.updateStatus, state: "checking", error: null };
  }
  renderAppUpdateCard();
  try {
    const st = await api("/api/app/update/check", { method: "POST", body: "{}" });
    state.updateStatus = st;
    renderAppUpdateCard();
    if (!silent) {
      if (st.state === "available" || st.state === "unsupported") {
        showToast(`发现新版本 v${st.latest_version}`);
      } else if (st.state === "up_to_date") {
        showToast(`当前 v${st.current_version} 已是最新版`);
      }
    }
    return st;
  } catch (err) {
    await refreshAppUpdateStatus(true);
    if (!silent) showToast(`检查更新失败：${err.message}`);
    return null;
  } finally {
    state.updateOperation = null;
    renderAppUpdateCard();
  }
}

async function handleDownloadAppUpdate() {
  if (state.updateOperation) return;
  state.updateOperation = "downloading";
  if (state.updateStatus) {
    state.updateStatus = {
      ...state.updateStatus,
      state: "downloading",
      error: null,
      downloaded_bytes: 0,
      download_progress: 0,
    };
  }
  renderAppUpdateCard();
  startUpdatePolling();
  try {
    const st = await api("/api/app/update/download", { method: "POST", body: "{}" });
    state.updateStatus = st;
    showToast(st.sha256_verified ? "更新包已下载且 SHA-256 校验通过" : "更新包已下载完成");
  } catch (err) {
    await refreshAppUpdateStatus(true);
    showToast(`下载更新失败：${err.message}`);
  } finally {
    stopUpdatePolling();
    state.updateOperation = null;
    renderAppUpdateCard();
  }
}

async function handleInstallAppUpdate() {
  if (state.updateOperation) return;
  closeModal("installUpdateModal");
  state.updateOperation = "installing";
  if (state.updateStatus) {
    state.updateStatus = { ...state.updateStatus, state: "installing", error: null };
  }
  renderAppUpdateCard();
  try {
    const st = await api("/api/app/update/install", { method: "POST", body: "{}" });
    state.updateStatus = st;
    showToast("正在应用更新并重启应用…");
  } catch (err) {
    await refreshAppUpdateStatus(true);
    showToast(`安装更新失败：${err.message}`);
  } finally {
    state.updateOperation = null;
    renderAppUpdateCard();
  }
}

async function handleExportData(format = "csv", communityId = null, days = 365) {
  try {
    const res = await exportNativeData(format, communityId, days);
    if (res && res.filename) {
      showToast(`已导出 ${res.filename}`);
    }
  } catch (err) {
    showToast(`导出失败：${err.message || err}`);
  }
}

function bindEvents() {
  initSpecularTracking();
  window.addEventListener("resize", updateAllGliders);

  $("sidebarFilter").addEventListener("input", () => {
    renderSidebar();
    if (state.viewMode === "leaderboard") renderOverviewPanorama();
    else if (state.viewMode === "map") renderCityMapView({ refit: false });
  });
  $("sidebarSort").addEventListener("change", (ev) => {
    state.sidebarSort = ev.target.value;
    renderSidebar();
  });

  document.querySelectorAll("#primaryNav .pnav-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      switchWorkspaceView(btn.dataset.view, true);
    });
  });

  document.querySelectorAll("[data-jump-view]").forEach((btn) => {
    btn.addEventListener("click", () => {
      switchWorkspaceView(btn.dataset.jumpView, true);
    });
  });

  const topCard = $("ovTopYieldCard");
  if (topCard) {
    const openTopCard = () => {
      const cid = Number(topCard.dataset.topCid);
      if (cid) selectCommunity(cid);
    };
    topCard.addEventListener("click", openTopCard);
    topCard.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter" || ev.key === " ") {
        ev.preventDefault();
        openTopCard();
      }
    });
  }

  const macroTabs = $("macroTrendTabs");
  if (macroTabs) {
    macroTabs.querySelectorAll(".seg-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        macroTabs.querySelectorAll(".seg-btn").forEach((b) => {
          const active = b === btn;
          b.classList.toggle("active", active);
          b.setAttribute("aria-selected", String(active));
        });
        state.macroTab = btn.dataset.mtab;
        updateGlider("macroTrendTabs");
        renderOverviewPanorama();
      });
    });
  }

  const detailTabs = $("detailSubTabs");
  if (detailTabs) {
    detailTabs.querySelectorAll(".seg-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        applyDetailSubTab(btn.dataset.dtab);
      });
    });
  }

  if ($("lbConfFilter")) {
    $("lbConfFilter").addEventListener("change", (ev) => {
      state.lbConfFilter = ev.target.value || "all";
      renderOverviewPanorama();
    });
  }

  $("lbSortTabs").querySelectorAll(".seg-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      $("lbSortTabs").querySelectorAll(".seg-btn").forEach((b) => {
        const active = b === btn;
        b.classList.toggle("active", active);
        b.setAttribute("aria-selected", String(active));
      });
      state.lbSort = btn.dataset.lbsort;
      updateGlider("lbSortTabs");
      renderOverviewPanorama();
    });
  });

  ["npDiscount", "npVacancy", "npHolding", "npTxCost"].forEach((id) => {
    $(id).addEventListener("input", applyLiveNetPreview);
  });

  $("netParamsForm").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    if (!state.selectedId) return;
    try {
      await api(`/api/communities/${state.selectedId}`, {
        method: "PATCH",
        body: JSON.stringify({
          sale_discount_pct: Number($("npDiscount").value),
          vacancy_months: Number($("npVacancy").value),
          annual_holding_cost_sqm: Number($("npHolding").value),
          tx_cost_pct: Number($("npTxCost").value),
        }),
      });
      await refreshOverview(true);
      showToast("已保存净回报参数并重算历史净租售比");
    } catch (err) {
      showToast(`保存失败：${err.message}`);
    }
  });

  $("trendMetricTabs").querySelectorAll(".seg-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      $("trendMetricTabs").querySelectorAll(".seg-btn").forEach((b) => {
        const active = b === btn;
        b.classList.toggle("active", active);
        b.setAttribute("aria-selected", String(active));
      });
      state.trendMetric = btn.dataset.metric;
      updateGlider("trendMetricTabs");
      renderTrendChart();
    });
  });

  $("auditTabs").querySelectorAll(".tab-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      $("auditTabs").querySelectorAll(".tab-btn").forEach((b) => {
        const active = b === btn;
        b.classList.toggle("active", active);
        b.setAttribute("aria-selected", String(active));
      });
      state.auditTab = btn.dataset.tab;
      renderListingsAudit();
    });
  });

  $("chkIncludeExcluded").addEventListener("change", async (ev) => {
    const nextVal = ev.target.checked;
    state.includeExcluded = nextVal;
    if (!state.selectedId) return;
    try {
      const res = await api(
        `/api/communities/${state.selectedId}/listings?include_excluded=${state.includeExcluded ? 1 : 0}`
      );
      state.selectedListings = res.listings || [];
      renderListingsAudit();
    } catch (err) {
      state.includeExcluded = !nextVal;
      ev.target.checked = !nextVal;
      showToast(`加载挂牌列表失败：${err.message}`);
    }
  });

  $("btnSyncAll").addEventListener("click", async () => {
    try {
      const res = await api("/api/sync", {
        method: "POST",
        body: JSON.stringify({ force: true }),
      });
      updateSyncBanner(res.sync_state);
      showToast("已启动全部小区实时采集");
    } catch (err) {
      showToast(`启动采集失败：${err.message}`);
    }
  });

  $("btnSyncOne").addEventListener("click", async () => {
    if (!state.selectedId) return;
    try {
      const res = await api("/api/sync", {
        method: "POST",
        body: JSON.stringify({ community_id: state.selectedId, force: true }),
      });
      updateSyncBanner(res.sync_state);
      showToast("已开始刷新该小区今日数据");
    } catch (err) {
      showToast(`刷新失败：${err.message}`);
    }
  });

  if ($("btnLocateOnMap")) {
    $("btnLocateOnMap").addEventListener("click", () => {
      if (state.selectedId) openCommunityOnMap(state.selectedId);
    });
  }

  $("btnOpenAdd").addEventListener("click", () => openAddModal("single"));
  if ($("btnRefreshMarketHistory")) {
    $("btnRefreshMarketHistory").addEventListener("click", handleRefreshMarketHistory);
  }
  if ($("addModeTabs")) {
    $("addModeTabs").querySelectorAll(".seg-btn").forEach((btn) => {
      btn.addEventListener("click", () => switchAddModalTab(btn.dataset.addtab));
    });
  }
  if ($("expQuickDistricts")) {
    $("expQuickDistricts").querySelectorAll("[data-exp-dist]").forEach((btn) => {
      btn.addEventListener("click", () => {
        $("expDistrict").value = btn.dataset.expDist;
        $("expQuickDistricts").querySelectorAll("[data-exp-dist]").forEach((b) => {
          b.classList.toggle("active", b === btn);
        });
        handleFetchDistrictHot();
      });
    });
  }
  if ($("btnFetchDistrictHot")) $("btnFetchDistrictHot").addEventListener("click", handleFetchDistrictHot);
  if ($("btnExpSelectAllNew")) {
    $("btnExpSelectAllNew").addEventListener("click", () => {
      document.querySelectorAll("#expResultsBox input.exp-chk:not(:disabled)").forEach((el) => {
        el.checked = true;
      });
      updateExpandSubmitLabel();
    });
  }
  if ($("btnExpClearSel")) {
    $("btnExpClearSel").addEventListener("click", () => {
      document.querySelectorAll("#expResultsBox input.exp-chk:not(:disabled)").forEach((el) => {
        el.checked = false;
      });
      updateExpandSubmitLabel();
    });
  }
  if ($("btnSubmitExpand")) $("btnSubmitExpand").addEventListener("click", handleSubmitExpand);
  if ($("btnSubmitPaste")) $("btnSubmitPaste").addEventListener("click", handleSubmitPaste);
  if ($("expCity")) $("expCity").addEventListener("input", (ev) => loadCityDatalist(ev.target.value));
  if ($("pasteCity")) $("pasteCity").addEventListener("input", (ev) => loadCityDatalist(ev.target.value));

  $("addCity").addEventListener("input", (ev) => loadCityDatalist(ev.target.value));
  $("btnSearchLive").addEventListener("click", handleLiveSearch);
  $("addSearchInput").addEventListener("keydown", (ev) => {
    if (ev.key === "Enter") {
      ev.preventDefault();
      handleLiveSearch();
    }
  });

  $("fSegment").addEventListener("change", (ev) => {
    const seg = ev.target.value;
    if (seg === "apartment") {
      $("fMinArea").value = "15";
      $("fMaxArea").value = "65";
    } else if (seg === "residential") {
      $("fMinArea").value = "66";
      $("fMaxArea").value = "220";
    } else if (seg === "villa") {
      $("fMinArea").value = "160";
      $("fMaxArea").value = "";
    } else {
      $("fMinArea").value = "";
      $("fMaxArea").value = "";
    }
  });

  $("addCommunityForm").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    $("addFormError").textContent = "";
    const btn = $("btnSubmitAdd");
    btn.disabled = true;
    try {
      const payload = {
        city: $("addCity").value.trim(),
        display_name: $("fDisplayName").value.trim(),
        district: $("fDistrict").value.trim(),
        search_keyword: $("fSearchKeyword").value.trim(),
        fang_newcode: $("fNewcode").value.trim(),
        source_preference: $("fSourcePref") ? $("fSourcePref").value : "",
        match_keywords: parseKeywordList($("fMatchKeywords").value),
        property_segment: $("fSegment").value,
        min_area: $("fMinArea").value || null,
        max_area: $("fMaxArea").value || null,
        room_counts: readRoomChips("fRoomChips"),
        title_include_keywords: parseKeywordList($("fTitleInclude").value),
        dedup_similar: $("fDedupSimilar").checked,
        notes: $("fNotes").value.trim(),
        sync_now: $("fSyncNow").checked,
      };
      const res = await api("/api/communities", {
        method: "POST",
        body: JSON.stringify(payload),
      });
      closeModal("addModal");
      state.selectedId = res.community.id;
      state.viewMode = "detail";
      await refreshOverview(true);
      if (res.sync_started) {
        startSyncPolling();
        showToast(`已添加「${res.community.display_name}」，正在后台采集首日数据`);
      } else {
        showToast(`已添加「${res.community.display_name}」`);
      }
    } catch (err) {
      $("addFormError").textContent = err.message;
    } finally {
      btn.disabled = false;
    }
  });

  $("btnEditComm").addEventListener("click", openEditModal);
  $("editCommunityForm").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    $("editFormError").textContent = "";
    const cid = Number($("eId").value);
    try {
      await api(`/api/communities/${cid}`, {
        method: "PATCH",
        body: JSON.stringify({
          display_name: $("eDisplayName").value.trim(),
          district: $("eDistrict").value.trim(),
          search_keyword: $("eSearchKeyword").value.trim(),
          match_keywords: parseKeywordList($("eMatchKeywords").value),
          exclude_keywords: parseKeywordList($("eExcludeKeywords").value),
          property_segment: $("eSegment").value,
          min_area: $("eMinArea").value || null,
          max_area: $("eMaxArea").value || null,
          room_counts: readRoomChips("eRoomChips"),
          title_include_keywords: parseKeywordList($("eTitleInclude").value),
          title_exclude_keywords: parseKeywordList($("eTitleExclude").value),
          dedup_similar: $("eDedupSimilar").checked,
          fang_newcode: $("eNewcode").value.trim(),
          source_preference: $("eSourcePref") ? $("eSourcePref").value : "",
          notes: $("eNotes").value.trim(),
        }),
      });
      closeModal("editModal");
      await refreshOverview(true);
      showToast("已保存监控参数修改");
    } catch (err) {
      $("editFormError").textContent = err.message;
    }
  });

  $("btnToggleEnabled").addEventListener("click", async () => {
    const item = getSelectedItem();
    if (!item) return;
    const nextState = !item.community.enabled;
    try {
      await api(`/api/communities/${item.community.id}`, {
        method: "PATCH",
        body: JSON.stringify({ enabled: nextState }),
      });
      await refreshOverview(true);
      showToast(nextState ? "已恢复每日自动采集" : "已暂停每日自动采集");
    } catch (err) {
      showToast(`状态切换失败：${err.message}`);
    }
  });

  $("btnDeleteComm").addEventListener("click", async () => {
    const item = getSelectedItem();
    if (!item) return;
    if (!confirm(`确认删除监控项「${item.community.display_name}」及其历史记录吗？`)) return;
    try {
      await api(`/api/communities/${item.community.id}`, { method: "DELETE" });
      await refreshOverview(false);
      showToast("已删除该监控项");
    } catch (err) {
      showToast(`删除失败：${err.message}`);
    }
  });

  bindSourceEvents({
    onOverviewRefresh: refreshOverview,
    loadCityDatalist,
  });

  bindInsightsEvents({
    onSelectCommunity: selectCommunity,
    onOpenSettings: () => {
      switchWorkspaceView("settings", true);
      requestAnimationFrame(() => {
        const el = $("settingsAlertsSection");
        if (el) el.scrollIntoView({ behavior: "smooth", block: "start" });
      });
    },
    onRefreshOverview: refreshOverview,
  });

  bindMapEvents({
    onSelectCommunity: selectCommunity,
    onRefreshOverview: refreshOverview,
    onSwitchToMap: () => switchWorkspaceView("map", true),
  });

  bindThemeEvents({
    onThemeChange: () => {
      syncSettingsAppearanceUI();
      redrawMapsForTheme();
    },
  });

  const openSettingsToggle = () => {
    if (state.viewMode === "settings") {
      switchWorkspaceView(state.previousViewMode || "overview", true);
    } else {
      switchWorkspaceView("settings", true);
    }
  };
  if ($("btnOpenSettings")) $("btnOpenSettings").addEventListener("click", openSettingsToggle);
  if ($("btnBackFromSettings")) {
    $("btnBackFromSettings").addEventListener("click", () => {
      switchWorkspaceView(state.previousViewMode || "overview", true);
    });
  }
  if ($("settingsThemeModeList")) {
    $("settingsThemeModeList").querySelectorAll("[data-set-tmode]").forEach((row) => {
      row.addEventListener("click", () => {
        applyTheme(row.dataset.setTmode, getThemeState().palette, { animate: true, notify: true });
      });
    });
  }
  if ($("btnCheckUpdate")) $("btnCheckUpdate").addEventListener("click", () => handleCheckAppUpdate(false));
  if ($("btnDownloadUpdate")) $("btnDownloadUpdate").addEventListener("click", handleDownloadAppUpdate);
  if ($("btnInstallUpdate")) {
    $("btnInstallUpdate").addEventListener("click", () => {
      const ver = (state.updateStatus && state.updateStatus.latest_version) || "新版本";
      if ($("installUpdateTitle")) $("installUpdateTitle").textContent = `安装 v${ver} 并重启？`;
      openModal("installUpdateModal");
    });
  }
  if ($("btnConfirmInstallUpdate")) {
    $("btnConfirmInstallUpdate").addEventListener("click", handleInstallAppUpdate);
  }
  if ($("btnOpenReleasePage")) {
    $("btnOpenReleasePage").addEventListener("click", () => {
      const url =
        (state.updateStatus && state.updateStatus.release_url) ||
        "https://github.com/yzbf-lin/home-yield-monitor/releases";
      openExternalUrl(url);
    });
  }
  if ($("btnOpenRepoLink")) {
    $("btnOpenRepoLink").addEventListener("click", () => {
      const url =
        (state.updateStatus && state.updateStatus.app_info && state.updateStatus.app_info.repo_url) ||
        "https://github.com/yzbf-lin/home-yield-monitor";
      openExternalUrl(url);
    });
  }
  if ($("btnSettingsOpenSchedule")) $("btnSettingsOpenSchedule").addEventListener("click", openScheduleModal);
  if ($("btnSettingsOpenDesktop")) $("btnSettingsOpenDesktop").addEventListener("click", openDesktopModal);
  if ($("btnRefreshTileCache")) {
    $("btnRefreshTileCache").addEventListener("click", () => refreshMapTileCacheStats(false));
  }
  if ($("btnClearTileCache")) {
    $("btnClearTileCache").addEventListener("click", handleClearMapTileCache);
  }
  if ($("chkCloseToTray")) $("chkCloseToTray").addEventListener("change", handleToggleCloseToTray);
  if ($("btnHideToTrayNow")) {
    $("btnHideToTrayNow").addEventListener("click", () => {
      hideWindowToTray().catch((err) => showToast(`缩入系统托盘失败：${err.message || err}`));
    });
  }

  $("btnInstallStartMenu").addEventListener("click", () =>
    mutateDesktopShortcut(
      { action: "install", workspace: true, start_menu: true, desktop: false },
      "已添加到 Windows 开始菜单（可按 Win 键搜索「小区租售比」）"
    )
  );
  $("btnInstallDesktopLnk").addEventListener("click", () =>
    mutateDesktopShortcut(
      { action: "install", workspace: true, start_menu: false, desktop: true },
      "已发送快捷方式到 Windows 桌面"
    )
  );
  $("btnInstallWorkspaceLnk").addEventListener("click", () =>
    mutateDesktopShortcut(
      { action: "install", workspace: true, start_menu: false, desktop: false },
      "已在项目根目录生成「小区租售比监测台.lnk」"
    )
  );
  $("btnRemoveSysShortcuts").addEventListener("click", () =>
    mutateDesktopShortcut(
      { action: "uninstall", workspace: false, start_menu: true, desktop: true },
      "已移除开始菜单与桌面快捷方式"
    )
  );

  $("scheduleForm").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    try {
      const res = await api("/api/schedule", {
        method: "POST",
        body: JSON.stringify({
          action: "install",
          time: $("schTime").value || "09:30",
          include_logon_catchup: $("schLogon").checked,
        }),
      });
      if (!res.ok) throw new Error(res.error || "安装失败");
      showToast(res.message || "已启用每日无感更新任务");
      await refreshOverview(true);
      await openScheduleModal();
    } catch (err) {
      showToast(`配置失败：${err.message}`);
    }
  });

  $("btnSchRunNow").addEventListener("click", async () => {
    try {
      const res = await api("/api/schedule", {
        method: "POST",
        body: JSON.stringify({ action: "run-now" }),
      });
      showToast(res.message || "已触发静默运行");
    } catch (err) {
      showToast(`触发失败：${err.message}`);
    }
  });

  $("btnSchUninstall").addEventListener("click", async () => {
    if (!confirm("确认移除 Windows 每日无感更新计划任务吗？")) return;
    try {
      await api("/api/schedule", {
        method: "POST",
        body: JSON.stringify({ action: "uninstall" }),
      });
      showToast("已移除每日定时任务");
      await refreshOverview(true);
      await openScheduleModal();
    } catch (err) {
      showToast(`移除定时任务失败：${err.message}`);
    }
  });

  document.querySelectorAll("[data-close-modal]").forEach((btn) => {
    btn.addEventListener("click", () => closeModal(btn.dataset.closeModal));
  });

  document.querySelectorAll(".modal-backdrop").forEach((bd) => {
    bd.addEventListener("click", (ev) => {
      if (ev.target === bd) closeModal(bd.id);
    });
  });

  document.addEventListener("click", async (ev) => {
    if (!isTauriApp()) return;

    const expLink = ev.target && ev.target.closest ? ev.target.closest('a[href^="/api/export"]') : null;
    if (expLink) {
      ev.preventDefault();
      const u = new URL(expLink.getAttribute("href"), "http://tauri.localhost");
      const format = u.searchParams.get("format") || "csv";
      const cidStr = u.searchParams.get("community_id");
      const daysStr = u.searchParams.get("days");
      await handleExportData(format, cidStr ? Number(cidStr) : null, daysStr ? Number(daysStr) : 365);
      return;
    }

    const extLink =
      ev.target && ev.target.closest
        ? ev.target.closest("a.listing-link, a[data-external-link]")
        : null;
    if (extLink && extLink.href && extLink.href.startsWith("http")) {
      ev.preventDefault();
      openExternalUrl(extLink.href);
    }
  });

  document.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape") {
      cancelManualPinPick();
      MODAL_IDS.forEach((id) => closeModal(id));
      return;
    }

    const tag = (ev.target && ev.target.tagName) || "";
    const isTyping =
      tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || (ev.target && ev.target.isContentEditable);

    if ((ev.ctrlKey || ev.metaKey) && !ev.altKey) {
      const keyLower = (ev.key || "").toLowerCase();
      if (keyLower === "k") {
        ev.preventDefault();
        const inp = $("sidebarFilter");
        if (inp) {
          inp.focus();
          inp.select();
        }
        return;
      }
      if (ev.shiftKey && keyLower === "d") {
        ev.preventDefault();
        toggleLightDark();
        return;
      }
      if (!ev.shiftKey && keyLower === "1" && !anyModalOpen()) {
        ev.preventDefault();
        switchWorkspaceView("overview", true);
        return;
      }
      if (!ev.shiftKey && keyLower === "2" && !anyModalOpen()) {
        ev.preventDefault();
        switchWorkspaceView("districts", true);
        return;
      }
      if (!ev.shiftKey && keyLower === "3" && !anyModalOpen()) {
        ev.preventDefault();
        switchWorkspaceView("leaderboard", true);
        return;
      }
      if (!ev.shiftKey && keyLower === "4" && !anyModalOpen()) {
        ev.preventDefault();
        switchWorkspaceView("detail", true);
        return;
      }
      if (!ev.shiftKey && keyLower === "5" && !anyModalOpen()) {
        ev.preventDefault();
        switchWorkspaceView("map", true);
        return;
      }
      if (!ev.shiftKey && keyLower === "n" && !anyModalOpen()) {
        ev.preventDefault();
        openAddModal();
        return;
      }
      if (!ev.shiftKey && ev.key === "," && !anyModalOpen()) {
        ev.preventDefault();
        switchWorkspaceView("settings", true);
        return;
      }
    }

    if (ev.altKey && !ev.ctrlKey && !ev.metaKey && (ev.key || "").toLowerCase() === "r") {
      ev.preventDefault();
      refreshOverview(true)
        .then(() => showToast("已刷新最新数据"))
        .catch((err) => showToast(`刷新失败：${err.message}`));
      return;
    }

    if (isTyping || anyModalOpen()) return;

    if (ev.key === "/") {
      ev.preventDefault();
      ev.stopPropagation();
      const inp = $("sidebarFilter");
      if (inp) {
        requestAnimationFrame(() => {
          inp.focus();
          inp.select();
        });
      }
    } else if (ev.key === "?") {
      ev.preventDefault();
      openDesktopModal();
    } else if (ev.key === "ArrowDown") {
      ev.preventDefault();
      stepSidebarSelection(1);
    } else if (ev.key === "ArrowUp") {
      ev.preventDefault();
      stepSidebarSelection(-1);
    }
  });
}

async function init() {
  initTheme({
    onThemeChange: () => {
      syncSettingsAppearanceUI();
      redrawMapsForTheme();
    },
  });
  initDesktopTitlebar();
  bindEvents();
  window.addEventListener("focus", () => {
    probeBackgroundSync(state.viewMode === "settings");
  });
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) {
      probeBackgroundSync(state.viewMode === "settings");
    }
  });
  setInterval(() => {
    if (!document.hidden && !state.syncPollTimer) {
      probeBackgroundSync(false);
    }
  }, 30000);
  refreshAppUpdateStatus(true);
  setTimeout(() => {
    handleCheckAppUpdate(true);
  }, 2500);
  try {
    await refreshOverview(false);
  } catch (err) {
    showToast(`初始化失败：${err.message}`);
  }
}

init();
