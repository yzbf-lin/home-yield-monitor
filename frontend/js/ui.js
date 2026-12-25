import { MODAL_IDS, fmt } from "./format.js";

export const state = {
  overview: null,
  selectedId: null,
  selectedDistrict: "ALL",
  sidebarSort: "default",
  lbSort: "gross_desc",
  viewMode: "overview",
  previousViewMode: "overview",
  macroTab: "yield_trend",
  detailTab: "trend",
  initializedView: false,
  selectedHistory: [],
  selectedListings: [],
  selectedInsights: null,
  marketInsights: null,
  radarTab: "bargains",
  lbConfFilter: "all",
  trendMetric: "annual_yield_pct",
  auditTab: "sale",
  includeExcluded: false,
  syncPollTimer: null,
  addModalTab: "single",
  expandCandidates: [],
  mapCity: null,
  mapLayer: "vector",
  mapMetric: "gross_yield",
  mapFocusCommunityId: null,
  mapSelectedCompoundKey: null,
  detailMapMode: "vector",
  geocodeState: null,
  updateStatus: null,
  updateOperation: null,
  updatePollTimer: null,
};

let toastTimer = null;

export const $ = (id) => document.getElementById(id);

export const REDUCED_MOTION = Boolean(
  typeof window !== "undefined" &&
    window.matchMedia &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
);

export function getSelectedItem() {
  if (!state.overview) return null;
  return state.overview.items.find((x) => x.community.id === state.selectedId) || null;
}

export function showToast(msg) {
  const el = $("toast");
  if (!el) return;
  el.textContent = msg;
  el.classList.remove("hidden");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => el.classList.add("hidden"), 3400);
}

export function openModal(id) {
  const el = $(id);
  if (!el) return;
  el.classList.remove("hidden");
  const body = el.querySelector(".modal-body");
  if (body) body.scrollTop = 0;
}

export function closeModal(id) {
  const el = $(id);
  if (el) el.classList.add("hidden");
}

export function anyModalOpen() {
  return MODAL_IDS.some((id) => {
    const el = $(id);
    return el && !el.classList.contains("hidden");
  });
}

export function updateGlider(containerId) {
  const wrap = $(containerId);
  if (!wrap) return;
  const glider = wrap.querySelector(".seg-glider");
  const active = wrap.querySelector(".seg-btn.active");
  if (!glider || !active) return;
  if (wrap.offsetWidth === 0) return;
  glider.style.width = `${active.offsetWidth}px`;
  glider.style.transform = `translateX(${active.offsetLeft - 3}px)`;
}

export function updateAllGliders() {
  requestAnimationFrame(() => {
    updateGlider("macroTrendTabs");
    updateGlider("radarTabs");
    updateGlider("detailSubTabs");
    updateGlider("addModeTabs");
    updateGlider("lbSortTabs");
    updateGlider("trendMetricTabs");
    updateGlider("mapMetricTabs");
    updateGlider("mapLayerTabs");
    updateGlider("detailMiniMapTabs");
  });
}

export function animateValue(el, targetNum, renderFn, duration = 260) {
  if (!el) return;
  if (targetNum === null || targetNum === undefined || Number.isNaN(Number(targetNum))) {
    el.innerHTML = "—";
    delete el.dataset.numVal;
    return;
  }
  const end = Number(targetNum);
  const prev = el.dataset.numVal !== undefined ? Number(el.dataset.numVal) : null;
  el.dataset.numVal = String(end);
  if (REDUCED_MOTION || prev === null || prev === end) {
    el.innerHTML = renderFn(end);
    return;
  }
  if (el._tweenRaf) cancelAnimationFrame(el._tweenRaf);
  const startTime = performance.now();
  const tick = (now) => {
    const t = Math.min(1, (now - startTime) / duration);
    const eased = 1 - Math.pow(1 - t, 3);
    const cur = prev + (end - prev) * eased;
    el.innerHTML = renderFn(cur);
    if (t < 1) {
      el._tweenRaf = requestAnimationFrame(tick);
    } else {
      el.innerHTML = renderFn(end);
      el._tweenRaf = null;
    }
  };
  el._tweenRaf = requestAnimationFrame(tick);
}

export function retriggerReveal(el) {
  if (!el || REDUCED_MOTION) return;
  el.classList.remove("view-stage");
  void el.offsetWidth;
  el.classList.add("view-stage");
}

export function renderDelta(elId, val, unit) {
  const el = $(elId);
  if (!el) return;
  el.className = "delta-badge tabular";
  if (val === null || val === undefined) {
    el.textContent = "";
    return;
  }
  const sign = val > 0 ? "+" : "";
  el.textContent = `${sign}${fmt(val, unit === "bp" ? 1 : 2)}${unit}`;
  if (val > 0) el.classList.add("delta-up");
  else if (val < 0) el.classList.add("delta-down");
}

export function initSpecularTracking() {
  if (REDUCED_MOTION) return;
  document.querySelectorAll(".specular-surface").forEach((el) => {
    let rafId = null;
    el.addEventListener(
      "pointermove",
      (ev) => {
        if (rafId) return;
        rafId = requestAnimationFrame(() => {
          const rect = el.getBoundingClientRect();
          const x = ((ev.clientX - rect.left) / rect.width) * 100;
          const y = ((ev.clientY - rect.top) / rect.height) * 100;
          el.style.setProperty("--mx", `${x.toFixed(1)}%`);
          el.style.setProperty("--my", `${y.toFixed(1)}%`);
          rafId = null;
        });
      },
      { passive: true }
    );
  });
}
