import { fmt, escapeHtml, median, assetGradeClass } from "./format.js";
import { api, loadMapTileSrc, openExternalUrl } from "./api.js";
import { state, getSelectedItem, $, REDUCED_MOTION, showToast, updateGlider } from "./ui.js";

const TILE_SIZE = 256;
const MAX_MERCATOR_LAT = 85.05112878;

export const MAP_METRICS = {
  gross_yield: {
    label: "毛租售比",
    unit: "%",
    digits: 2,
    getValue: (item) => item?.latest?.annual_yield_pct ?? null,
    getDistrictValue: (d) => d?.median_gross_yield_pct ?? null,
    range: [1.5, 4.5],
    invert: false,
  },
  net_yield: {
    label: "净租售比",
    unit: "%",
    digits: 2,
    getValue: (item) => item?.latest?.net_annual_yield_pct ?? null,
    getDistrictValue: (d) => d?.median_net_yield_pct ?? null,
    range: [1.0, 3.8],
    invert: false,
  },
  sale_unit: {
    label: "二手房单价",
    unit: "元/㎡",
    digits: 0,
    getValue: (item) => item?.latest?.sale_unit_median ?? null,
    getDistrictValue: (d) => d?.median_sale_unit ?? null,
    range: null,
    invert: false,
  },
  asset_score: {
    label: "综合评分",
    unit: "分",
    digits: 0,
    getValue: (item) => item?.insights_summary?.total_score ?? null,
    getDistrictValue: null,
    range: [45, 85],
    invert: false,
  },
};

export function lngLatToWorld(lng, lat) {
  const clampedLat = Math.max(-MAX_MERCATOR_LAT, Math.min(MAX_MERCATOR_LAT, Number(lat) || 0));
  const x = (Number(lng) + 180) / 360;
  const sinLat = Math.sin((clampedLat * Math.PI) / 180);
  const y = 0.5 - Math.log((1 + sinLat) / (1 - sinLat)) / (4 * Math.PI);
  return { x, y };
}

export function worldToLngLat(x, y) {
  const lng = x * 360 - 180;
  const n = Math.PI - 2 * Math.PI * y;
  const lat = (180 / Math.PI) * Math.atan(0.5 * (Math.exp(n) - Math.exp(-n)));
  return { lng, lat };
}

export function haversineKm(lat1, lng1, lat2, lng2) {
  const R = 6371;
  const toRad = (deg) => (deg * Math.PI) / 180;
  const dLat = toRad(lat2 - lat1);
  const dLng = toRad(lng2 - lng1);
  const a =
    Math.sin(dLat / 2) ** 2 +
    Math.cos(toRad(lat1)) * Math.cos(toRad(lat2)) * Math.sin(dLng / 2) ** 2;
  return 2 * R * Math.asin(Math.min(1, Math.sqrt(a)));
}

export function normalizeDistrictName(name) {
  const s = String(name || "").trim();
  if (!s) return "";
  for (const suf of ["特别行政区", "自治州", "地区", "区", "县", "市", "盟"]) {
    if (s.length > suf.length + 1 && s.endsWith(suf)) {
      return s.slice(0, -suf.length);
    }
  }
  return s;
}

export function isValidChinaCoord(lat, lng) {
  const la = Number(lat);
  const lo = Number(lng);
  return Number.isFinite(la) && Number.isFinite(lo) && la >= 3 && la <= 54 && lo >= 73 && lo <= 136;
}

export function extractCommunityLocation(item) {
  const c = item?.community || {};
  const bm = item?.latest?.source_meta?.benchmark || {};
  const lat = c.latitude != null ? Number(c.latitude) : bm.latitude != null ? Number(bm.latitude) : null;
  const lng = c.longitude != null ? Number(c.longitude) : bm.longitude != null ? Number(bm.longitude) : null;
  const hasCoords = isValidChinaCoord(lat, lng);
  return {
    lat: hasCoords ? lat : null,
    lng: hasCoords ? lng : null,
    hasCoords,
    address: (c.geo_address || bm.address || "").trim(),
    bizcircle: (c.geo_bizcircle || bm.bizcircle || "").trim(),
    geoSource: (c.geo_source || (hasCoords && bm.source ? bm.source : "")).trim(),
  };
}

export function computeGeoJsonBounds(geojson) {
  let minLng = Infinity;
  let minLat = Infinity;
  let maxLng = -Infinity;
  let maxLat = -Infinity;

  const visit = (coords) => {
    if (!Array.isArray(coords) || !coords.length) return;
    if (typeof coords[0] === "number" && typeof coords[1] === "number") {
      if (coords[0] < minLng) minLng = coords[0];
      if (coords[1] < minLat) minLat = coords[1];
      if (coords[0] > maxLng) maxLng = coords[0];
      if (coords[1] > maxLat) maxLat = coords[1];
      return;
    }
    for (const child of coords) visit(child);
  };

  for (const feat of geojson?.features || []) {
    if (feat?.geometry?.coordinates) visit(feat.geometry.coordinates);
  }
  if (!Number.isFinite(minLng)) return null;
  return { minLng, minLat, maxLng, maxLat };
}

function pointInRing(lng, lat, ring) {
  let inside = false;
  for (let i = 0, j = ring.length - 1; i < ring.length; j = i++) {
    const xi = ring[i][0];
    const yi = ring[i][1];
    const xj = ring[j][0];
    const yj = ring[j][1];
    const intersect = yi > lat !== yj > lat && lng < ((xj - xi) * (lat - yi)) / (yj - yi + 1e-15) + xi;
    if (intersect) inside = !inside;
  }
  return inside;
}

export function pointInFeature(lng, lat, feature) {
  const geom = feature?.geometry;
  if (!geom || !geom.coordinates) return false;
  if (geom.type === "Polygon") {
    if (!pointInRing(lng, lat, geom.coordinates[0] || [])) return false;
    for (let h = 1; h < geom.coordinates.length; h++) {
      if (pointInRing(lng, lat, geom.coordinates[h])) return false;
    }
    return true;
  }
  if (geom.type === "MultiPolygon") {
    for (const poly of geom.coordinates) {
      if (pointInRing(lng, lat, poly[0] || [])) {
        let inHole = false;
        for (let h = 1; h < poly.length; h++) {
          if (pointInRing(lng, lat, poly[h])) {
            inHole = true;
            break;
          }
        }
        if (!inHole) return true;
      }
    }
  }
  return false;
}

export function buildAmapExternalUrl(lng, lat, name) {
  if (!isValidChinaCoord(lat, lng)) return "";
  return `https://uri.amap.com/marker?position=${Number(lng).toFixed(6)},${Number(lat).toFixed(6)}&name=${encodeURIComponent(name || "小区位置")}&callnative=0`;
}

export function groupMapCompounds(items, metricKey = "gross_yield") {
  const metricDef = MAP_METRICS[metricKey] || MAP_METRICS.gross_yield;
  const groups = [];

  for (const item of items || []) {
    const loc = extractCommunityLocation(item);
    if (!loc.hasCoords) continue;
    const c = item.community;

    let target = groups.find((g) => {
      if (g.city !== c.city) return false;
      if (c.fang_newcode && g.fangNewcode && c.fang_newcode === g.fangNewcode) return true;
      return Math.abs(g.lat - loc.lat) < 0.00045 && Math.abs(g.lng - loc.lng) < 0.00045;
    });

    if (!target) {
      target = {
        key: `${c.city}:${loc.lat.toFixed(4)},${loc.lng.toFixed(4)}`,
        city: c.city,
        district: c.district || "",
        fangNewcode: c.fang_newcode || "",
        name: c.search_keyword || c.display_name,
        displayName: c.display_name,
        lat: loc.lat,
        lng: loc.lng,
        address: loc.address,
        bizcircle: loc.bizcircle,
        geoSource: loc.geoSource,
        tracks: [],
      };
      groups.push(target);
    }

    target.tracks.push(item);
    if (!target.address && loc.address) target.address = loc.address;
    if (!target.bizcircle && loc.bizcircle) target.bizcircle = loc.bizcircle;
  }

  for (const g of groups) {
    g.tracks.sort(
      (a, b) =>
        Number(b?.latest?.annual_yield_pct ?? -1) - Number(a?.latest?.annual_yield_pct ?? -1)
    );
    const primary = g.tracks[0];
    if (g.tracks.length === 1) {
      g.label = primary.community.display_name;
    } else {
      g.label = primary.community.search_keyword || primary.community.display_name;
    }
    const vals = g.tracks.map((it) => metricDef.getValue(it)).filter((v) => v != null && Number.isFinite(Number(v))).map(Number);
    g.metricValue =
      metricKey === "sale_unit"
        ? median(vals)
        : vals.length
          ? Math.max(...vals)
          : null;
    g.bestGross = primary?.latest?.annual_yield_pct ?? null;
    g.bestNet = primary?.latest?.net_annual_yield_pct ?? null;
    g.saleUnit = median(g.tracks.map((it) => it?.latest?.sale_unit_median).filter((v) => v != null));
    g.primaryId = primary?.community?.id ?? null;
    g.communityIds = g.tracks.map((it) => it.community.id);
    g.districts = Array.from(new Set(g.tracks.map((it) => it.community.district).filter(Boolean)));
  }

  return groups;
}

export function findNearestCompounds(targetItem, allItems, limit = 3) {
  const targetLoc = extractCommunityLocation(targetItem);
  if (!targetLoc.hasCoords) return [];
  const targetCity = targetItem?.community?.city || "";
  const targetFang = targetItem?.community?.fang_newcode || "";
  const compounds = groupMapCompounds(
    (allItems || []).filter((it) => it.community.city === targetCity),
    "gross_yield"
  );

  const scored = [];
  for (const comp of compounds) {
    if (comp.communityIds.includes(targetItem.community.id)) continue;
    if (targetFang && comp.fangNewcode && comp.fangNewcode === targetFang) continue;
    const dist = haversineKm(targetLoc.lat, targetLoc.lng, comp.lat, comp.lng);
    if (dist < 0.04) continue;
    scored.push({
      communityId: comp.primaryId,
      name: comp.label,
      district: comp.district,
      distanceKm: dist,
      grossYield: comp.bestGross,
      netYield: comp.bestNet,
      saleUnit: comp.saleUnit,
      trackCount: comp.tracks.length,
    });
  }
  scored.sort((a, b) => a.distanceKm - b.distanceKm);
  return scored.slice(0, limit);
}

export function buildDistrictMetricMap(geojson, cityItems, districtSummary, metricKey = "gross_yield") {
  const metricDef = MAP_METRICS[metricKey] || MAP_METRICS.gross_yield;
  const features = geojson?.features || [];
  const byFeature = new Map();

  const summaryByNorm = new Map();
  for (const d of districtSummary || []) {
    summaryByNorm.set(normalizeDistrictName(d.district), d);
  }

  const itemsByNorm = new Map();
  for (const it of cityItems || []) {
    const key = normalizeDistrictName(it.community.district);
    if (!itemsByNorm.has(key)) itemsByNorm.set(key, []);
    itemsByNorm.get(key).push(it);
  }

  for (const feat of features) {
    const fname = feat?.properties?.name || "";
    const norm = normalizeDistrictName(fname);
    const matchedItems = [...(itemsByNorm.get(norm) || [])];
    const matchedIds = new Set(matchedItems.map((it) => it.community.id));
    const subDistrictLabels = new Set();

    for (const it of cityItems || []) {
      if (matchedIds.has(it.community.id)) continue;
      const loc = extractCommunityLocation(it);
      if (loc.hasCoords && pointInFeature(loc.lng, loc.lat, feat)) {
        matchedItems.push(it);
        matchedIds.add(it.community.id);
        if (it.community.district && normalizeDistrictName(it.community.district) !== norm) {
          subDistrictLabels.add(it.community.district);
        }
      }
    }

    const sumRow = summaryByNorm.get(norm) || null;
    const metricVals = matchedItems
      .map((it) => metricDef.getValue(it))
      .filter((v) => v != null && Number.isFinite(Number(v)))
      .map(Number);
    const grossVals = matchedItems
      .map((it) => it?.latest?.annual_yield_pct)
      .filter((v) => v != null)
      .map(Number);
    const netVals = matchedItems
      .map((it) => it?.latest?.net_annual_yield_pct)
      .filter((v) => v != null)
      .map(Number);
    const saleVals = matchedItems
      .map((it) => it?.latest?.sale_unit_median)
      .filter((v) => v != null && v > 0)
      .map(Number);

    const metricVal = metricVals.length
      ? median(metricVals)
      : sumRow && metricDef.getDistrictValue
        ? metricDef.getDistrictValue(sumRow)
        : null;

    byFeature.set(fname, {
      name: fname,
      norm,
      count: matchedItems.length || (sumRow ? sumRow.item_count : 0),
      metricValue: metricVal,
      grossMedian: grossVals.length ? median(grossVals) : sumRow?.median_gross_yield_pct ?? null,
      netMedian: netVals.length ? median(netVals) : sumRow?.median_net_yield_pct ?? null,
      saleMedian: saleVals.length ? median(saleVals) : sumRow?.median_sale_unit ?? null,
      subLabels: Array.from(subDistrictLabels),
      items: matchedItems,
    });
  }
  return byFeature;
}

function dedupLabels(parts) {
  const out = [];
  const seen = new Set();
  for (const raw of parts || []) {
    const s = String(raw || "").trim();
    if (!s) continue;
    const key = normalizeDistrictName(s) || s;
    if (seen.has(key) || seen.has(s)) continue;
    seen.add(key);
    seen.add(s);
    out.push(s);
  }
  return out;
}

function readThemeTokens() {
  const cs = getComputedStyle(document.documentElement);
  const dark = document.documentElement.dataset.theme === "dark";
  const get = (k, fb) => (cs.getPropertyValue(k) || "").trim() || fb;
  return {
    dark,
    ink: get("--ink", dark ? "#f8fafc" : "#0f172b"),
    inkSecondary: get("--ink-secondary", dark ? "#cad5e2" : "#45556c"),
    inkMuted: get("--ink-muted", dark ? "#90a1b9" : "#62748e"),
    accent: get("--accent", dark ? "#34d399" : "#059669"),
    accentRgb: get("--accent-rgb", dark ? "52, 211, 153" : "5, 150, 105"),
    river: get("--river", dark ? "#38bdf8" : "#0284c7"),
    riverRgb: get("--river-rgb", dark ? "56, 189, 248" : "2, 132, 199"),
    warn: get("--warn", dark ? "#fb7185" : "#e11d48"),
    surfaceRgb: get("--surface-rgb", dark ? "15, 23, 43" : "255, 255, 255"),
  };
}

function parseRgbTriplet(rgbStr, fallback = [5, 150, 105]) {
  const parts = String(rgbStr || "")
    .split(",")
    .map((x) => Number(x.trim()));
  return parts.length === 3 && parts.every(Number.isFinite) ? parts : fallback;
}

function lerpColor(rgbA, rgbB, t, alpha = 1) {
  const clamped = Math.max(0, Math.min(1, t));
  const r = Math.round(rgbA[0] + (rgbB[0] - rgbA[0]) * clamped);
  const g = Math.round(rgbA[1] + (rgbB[1] - rgbA[1]) * clamped);
  const b = Math.round(rgbA[2] + (rgbB[2] - rgbA[2]) * clamped);
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

function tileLayersFor(mode) {
  if (mode === "satellite") {
    return [
      { layer: "satellite", mime: "image/jpeg" },
      { layer: "sat_label", mime: "image/png" },
    ];
  }
  return [{ layer: "street", mime: "image/png" }];
}

function niceScaleMeters(metersPerPx) {
  const target = metersPerPx * 92;
  const steps = [50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000, 50000, 100000];
  let best = steps[steps.length - 1];
  for (const s of steps) {
    if (s >= target * 0.7) {
      best = s;
      break;
    }
  }
  const px = best / metersPerPx;
  const label = best >= 1000 ? `${best / 1000} km` : `${best} m`;
  return { px, label };
}

class TerritoryMapCanvas {
  constructor(container, opts = {}) {
    this.container = container;
    this.opts = {
      compact: Boolean(opts.compact),
      onSelectCompound: opts.onSelectCompound || null,
      onSelectDistrict: opts.onSelectDistrict || null,
      onPickCoord: opts.onPickCoord || null,
    };

    this.mode = opts.initialMode || "vector"; // vector | street | satellite
    this.metric = opts.initialMetric || "gross_yield";
    this.center = { lng: 119.306, lat: 26.075 };
    this.zoom = 10.2;
    this.minZoom = 6;
    this.maxZoom = 17.5;

    this.geojson = null;
    this.cityCenter = null;
    this.compounds = [];
    this.districtMetrics = new Map();
    this.metricDomain = [1.5, 4.5];
    this.selectedDistrict = "ALL";
    this.highlightedDistrict = null;
    this.selectedCompoundKey = null;
    this.focusedCommunityId = null;
    this.hoveredCompound = null;
    this.hoveredDistrict = null;
    this.pickMode = false;

    this.width = 640;
    this.height = 420;
    this.dpr = window.devicePixelRatio || 1;
    this.dragging = false;
    this.dragMoved = false;
    this.dragStart = null;
    this.dragOriginCenter = null;

    this.tileCache = new Map();
    this.renderedMarkers = [];
    this.pulseRaf = null;
    this.renderQueued = false;

    this._buildDom();
    this._bindEvents();
  }

  _buildDom() {
    this.container.innerHTML = "";
    this.stage = document.createElement("div");
    this.stage.className = "hv-map-stage";

    this.tileLayer = document.createElement("div");
    this.tileLayer.className = "hv-map-tiles hidden";

    this.canvas = document.createElement("canvas");
    this.canvas.className = "hv-map-canvas";

    this.tooltip = document.createElement("div");
    this.tooltip.className = "hv-map-tooltip hidden";

    this.stage.appendChild(this.tileLayer);
    this.stage.appendChild(this.canvas);
    this.stage.appendChild(this.tooltip);
    this.container.appendChild(this.stage);

    this.ctx = this.canvas.getContext("2d");
    this.resizeObserver = new ResizeObserver(() => this.resize());
    this.resizeObserver.observe(this.stage);
    this.resize();
  }

  resize() {
    const rect = this.stage.getBoundingClientRect();
    if (rect.width < 10 || rect.height < 10) return;
    this.width = Math.round(rect.width);
    this.height = Math.round(rect.height);
    this.dpr = Math.min(window.devicePixelRatio || 1, 2);
    this.canvas.width = Math.round(this.width * this.dpr);
    this.canvas.height = Math.round(this.height * this.dpr);
    this.canvas.style.width = `${this.width}px`;
    this.canvas.style.height = `${this.height}px`;
    this.requestRender();
  }

  setMode(mode) {
    this.mode = ["vector", "street", "satellite"].includes(mode) ? mode : "vector";
    this.tileLayer.classList.toggle("hidden", this.mode === "vector");
    this.tileLayer.classList.toggle("mode-street", this.mode === "street");
    this.tileLayer.classList.toggle("mode-satellite", this.mode === "satellite");
    if (this.mode === "vector") {
      this._clearTiles();
    }
    this.requestRender();
  }

  setPickMode(active) {
    this.pickMode = Boolean(active);
    this.stage.classList.toggle("is-pick-mode", this.pickMode);
    if (this.pickMode) {
      this.tooltip.classList.add("hidden");
    }
    this.requestRender();
  }

  setData({
    geojson,
    cityCenter,
    compounds,
    districtMetrics,
    metric,
    selectedDistrict,
    selectedCompoundKey,
    focusedCommunityId,
  }) {
    if (geojson !== undefined) this.geojson = geojson;
    if (cityCenter !== undefined) this.cityCenter = cityCenter;
    if (compounds !== undefined) this.compounds = compounds || [];
    if (districtMetrics !== undefined) this.districtMetrics = districtMetrics || new Map();
    if (metric !== undefined) this.metric = metric;
    if (selectedDistrict !== undefined) this.selectedDistrict = selectedDistrict || "ALL";
    if (selectedCompoundKey !== undefined) this.selectedCompoundKey = selectedCompoundKey;
    if (focusedCommunityId !== undefined) this.focusedCommunityId = focusedCommunityId;

    this._computeMetricDomain();
    this.requestRender();
    this._syncPulseLoop();
  }

  _computeMetricDomain() {
    const def = MAP_METRICS[this.metric] || MAP_METRICS.gross_yield;
    if (def.range) {
      this.metricDomain = def.range;
      return;
    }
    const vals = [];
    for (const comp of this.compounds) {
      if (comp.metricValue != null && Number.isFinite(comp.metricValue)) vals.push(comp.metricValue);
    }
    for (const dm of this.districtMetrics.values()) {
      if (dm.metricValue != null && Number.isFinite(dm.metricValue)) vals.push(dm.metricValue);
    }
    if (vals.length >= 2) {
      vals.sort((a, b) => a - b);
      const lo = vals[Math.floor(vals.length * 0.1)];
      const hi = vals[Math.min(vals.length - 1, Math.ceil(vals.length * 0.9))];
      this.metricDomain = hi > lo ? [lo, hi] : [lo * 0.85, hi * 1.15];
    } else if (vals.length === 1) {
      this.metricDomain = [vals[0] * 0.8, vals[0] * 1.2];
    } else {
      this.metricDomain = [10000, 35000];
    }
  }

  project(lng, lat) {
    const scale = TILE_SIZE * Math.pow(2, this.zoom);
    const cw = lngLatToWorld(this.center.lng, this.center.lat);
    const pw = lngLatToWorld(lng, lat);
    return {
      x: (pw.x - cw.x) * scale + this.width / 2,
      y: (pw.y - cw.y) * scale + this.height / 2,
    };
  }

  unproject(px, py) {
    const scale = TILE_SIZE * Math.pow(2, this.zoom);
    const cw = lngLatToWorld(this.center.lng, this.center.lat);
    const wx = (px - this.width / 2) / scale + cw.x;
    const wy = (py - this.height / 2) / scale + cw.y;
    return worldToLngLat(wx, wy);
  }

  fitBounds(bounds, padPx = 36, maxZ = 14.5) {
    if (!bounds) return;
    const w = Math.max(120, this.width - padPx * 2);
    const h = Math.max(100, this.height - padPx * 2);
    const nw = lngLatToWorld(bounds.minLng, bounds.maxLat);
    const se = lngLatToWorld(bounds.maxLng, bounds.minLat);
    const dx = Math.max(1e-6, Math.abs(se.x - nw.x));
    const dy = Math.max(1e-6, Math.abs(se.y - nw.y));
    const zX = Math.log2(w / (dx * TILE_SIZE));
    const zY = Math.log2(h / (dy * TILE_SIZE));
    const nextZoom = Math.max(this.minZoom, Math.min(maxZ, Math.min(zX, zY)));
    const mid = worldToLngLat((nw.x + se.x) / 2, (nw.y + se.y) / 2);
    this.center = mid;
    this.zoom = nextZoom;
    this.requestRender();
  }

  fitCity(padPx = null) {
    const bounds = computeGeoJsonBounds(this.geojson);
    if (bounds) {
      this.fitBounds(bounds, padPx ?? (this.opts.compact ? 18 : 42), 13.5);
    } else if (this.cityCenter) {
      this.center = { lng: this.cityCenter[0], lat: this.cityCenter[1] };
      this.zoom = 10.5;
      this.requestRender();
    }
  }

  fitPoints(points, padPx = 56, maxZ = 14.2) {
    if (!points || !points.length) {
      this.fitCity();
      return;
    }
    if (points.length === 1) {
      this.center = { lng: points[0].lng, lat: points[0].lat };
      this.zoom = Math.min(maxZ, 13.8);
      this.requestRender();
      return;
    }
    let minLng = Infinity;
    let minLat = Infinity;
    let maxLng = -Infinity;
    let maxLat = -Infinity;
    for (const p of points) {
      if (p.lng < minLng) minLng = p.lng;
      if (p.lat < minLat) minLat = p.lat;
      if (p.lng > maxLng) maxLng = p.lng;
      if (p.lat > maxLat) maxLat = p.lat;
    }
    const padLng = Math.max(0.012, (maxLng - minLng) * 0.14);
    const padLat = Math.max(0.009, (maxLat - minLat) * 0.14);
    this.fitBounds(
      {
        minLng: minLng - padLng,
        minLat: minLat - padLat,
        maxLng: maxLng + padLng,
        maxLat: maxLat + padLat,
      },
      padPx,
      maxZ
    );
  }

  focusCoord(lng, lat, targetZoom = 14.6) {
    if (!isValidChinaCoord(lat, lng)) return;
    this.center = { lng: Number(lng), lat: Number(lat) };
    this.zoom = Math.max(this.minZoom, Math.min(this.maxZoom, targetZoom));
    this.requestRender();
  }

  zoomBy(delta, anchorPx = null) {
    const nextZoom = Math.max(this.minZoom, Math.min(this.maxZoom, this.zoom + delta));
    if (Math.abs(nextZoom - this.zoom) < 0.001) return;
    if (anchorPx) {
      const before = this.unproject(anchorPx.x, anchorPx.y);
      this.zoom = nextZoom;
      const afterPx = this.project(before.lng, before.lat);
      const scale = TILE_SIZE * Math.pow(2, this.zoom);
      const cw = lngLatToWorld(this.center.lng, this.center.lat);
      const dxWorld = (afterPx.x - anchorPx.x) / scale;
      const dyWorld = (afterPx.y - anchorPx.y) / scale;
      this.center = worldToLngLat(cw.x + dxWorld, cw.y + dyWorld);
    } else {
      this.zoom = nextZoom;
    }
    this.requestRender();
  }

  requestRender() {
    if (this.renderQueued) return;
    this.renderQueued = true;
    requestAnimationFrame(() => {
      this.renderQueued = false;
      this._render();
    });
  }

  _syncPulseLoop() {
    const hasFocus = Boolean(
      !REDUCED_MOTION &&
        (this.selectedCompoundKey || this.focusedCommunityId != null) &&
        this.compounds.some(
          (c) =>
            c.key === this.selectedCompoundKey ||
            (this.focusedCommunityId != null && c.communityIds.includes(this.focusedCommunityId))
        )
    );
    if (hasFocus && !this.pulseRaf) {
      const tick = () => {
        if (!this.stage.isConnected || this.stage.offsetParent === null) {
          this.pulseRaf = null;
          return;
        }
        this._render();
        this.pulseRaf = requestAnimationFrame(tick);
      };
      this.pulseRaf = requestAnimationFrame(tick);
    } else if (!hasFocus && this.pulseRaf) {
      cancelAnimationFrame(this.pulseRaf);
      this.pulseRaf = null;
    }
  }

  _disposeTileEntry(entry) {
    if (!entry) return;
    entry.alive = false;
    if (entry.revoke) {
      entry.revoke();
      entry.revoke = null;
    }
    if (entry.img) entry.img.remove();
  }

  _clearTiles() {
    for (const entry of this.tileCache.values()) {
      this._disposeTileEntry(entry);
    }
    this.tileLayer.innerHTML = "";
    this.tileCache.clear();
  }

  _renderTiles() {
    if (this.mode === "vector") return;
    const tz = Math.max(4, Math.min(18, Math.round(this.zoom)));
    const tileScale = Math.pow(2, this.zoom - tz);
    const tilePx = TILE_SIZE * tileScale;
    const n = Math.pow(2, tz);

    const cw = lngLatToWorld(this.center.lng, this.center.lat);
    const centerWorldPxX = cw.x * n * tilePx;
    const centerWorldPxY = cw.y * n * tilePx;
    const originX = centerWorldPxX - this.width / 2;
    const originY = centerWorldPxY - this.height / 2;

    const minTx = Math.floor(originX / tilePx) - 1;
    const maxTx = Math.floor((originX + this.width) / tilePx) + 1;
    const minTy = Math.max(0, Math.floor(originY / tilePx) - 1);
    const maxTy = Math.min(n - 1, Math.floor((originY + this.height) / tilePx) + 1);

    const layers = tileLayersFor(this.mode);
    const visibleKeys = new Set();
    for (let tx = minTx; tx <= maxTx; tx++) {
      const wrapX = ((tx % n) + n) % n;
      for (let ty = minTy; ty <= maxTy; ty++) {
        layers.forEach(({ layer, mime }, layerIdx) => {
          const key = `${this.mode}:${layer}:${tz}:${tx}:${ty}`;
          visibleKeys.add(key);
          let entry = this.tileCache.get(key);
          if (!entry) {
            const img = document.createElement("img");
            img.className = layerIdx === 0 ? "hv-map-tile" : "hv-map-tile hv-map-tile-overlay";
            img.alt = "";
            img.decoding = "async";
            img.draggable = false;
            img.addEventListener("error", () => {
              img.classList.add("is-error");
            });
            entry = { img, revoke: null, alive: true };
            this.tileCache.set(key, entry);
            this.tileLayer.appendChild(img);

            loadMapTileSrc(layer, tz, wrapX, ty, mime)
              .then(({ src, revoke }) => {
                if (!entry.alive) {
                  if (revoke) revoke();
                  return;
                }
                entry.revoke = revoke;
                img.src = src;
              })
              .catch(() => {
                if (entry.alive) img.classList.add("is-error");
              });
          }
          const left = tx * tilePx - originX;
          const top = ty * tilePx - originY;
          entry.img.style.width = `${Math.ceil(tilePx + 0.6)}px`;
          entry.img.style.height = `${Math.ceil(tilePx + 0.6)}px`;
          entry.img.style.transform = `translate3d(${Math.round(left)}px, ${Math.round(top)}px, 0)`;
          entry.img.style.display = "block";
        });
      }
    }

    for (const [key, entry] of this.tileCache.entries()) {
      if (!visibleKeys.has(key)) {
        if (this.tileCache.size > 110 || !key.startsWith(`${this.mode}:`)) {
          this._disposeTileEntry(entry);
          this.tileCache.delete(key);
        } else {
          entry.img.style.display = "none";
        }
      }
    }
  }

  _colorForMetric(val, tokens, alpha = 1) {
    if (val == null || !Number.isFinite(val)) {
      return tokens.dark
        ? `rgba(148, 163, 184, ${alpha * 0.24})`
        : `rgba(148, 163, 184, ${alpha * 0.22})`;
    }
    const [lo, hi] = this.metricDomain;
    const t = hi > lo ? (val - lo) / (hi - lo) : 0.5;
    const riverRgb = parseRgbTriplet(tokens.riverRgb, [2, 132, 199]);
    const accentRgb = parseRgbTriplet(tokens.accentRgb, [5, 150, 105]);
    const lowRgb = tokens.dark ? [51, 65, 85] : [186, 230, 253];
    if (t < 0.45) {
      return lerpColor(lowRgb, riverRgb, t / 0.45, alpha);
    }
    return lerpColor(riverRgb, accentRgb, (t - 0.45) / 0.55, alpha);
  }

  _markerColor(val, tokens) {
    if (val == null || !Number.isFinite(val)) {
      return tokens.inkMuted;
    }
    const [lo, hi] = this.metricDomain;
    const t = Math.max(0, Math.min(1, hi > lo ? (val - lo) / (hi - lo) : 0.5));
    const riverRgb = parseRgbTriplet(tokens.riverRgb, [2, 132, 199]);
    const accentRgb = parseRgbTriplet(tokens.accentRgb, [5, 150, 105]);
    const slateRgb = tokens.dark ? [148, 163, 184] : [100, 116, 139];
    if (t < 0.35) return lerpColor(slateRgb, riverRgb, t / 0.35, 1);
    return lerpColor(riverRgb, accentRgb, (t - 0.35) / 0.65, 1);
  }

  _tracePolygon(ctx, rings) {
    for (const ring of rings) {
      if (!ring || ring.length < 2) continue;
      for (let i = 0; i < ring.length; i++) {
        const pt = this.project(ring[i][0], ring[i][1]);
        if (i === 0) ctx.moveTo(pt.x, pt.y);
        else ctx.lineTo(pt.x, pt.y);
      }
      ctx.closePath();
    }
  }

  _render() {
    this._renderTiles();
    const ctx = this.ctx;
    if (!ctx) return;

    const tokens = readThemeTokens();
    const isVector = this.mode === "vector";
    const isSat = this.mode === "satellite";

    ctx.save();
    ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    ctx.clearRect(0, 0, this.width, this.height);

    // Subtle cartographic graticule in vector mode
    if (isVector) {
      this._drawGraticule(ctx, tokens);
    }

    // Draw city & district territory polygons
    const features = this.geojson?.features || [];
    const selDistNorm =
      this.selectedDistrict && this.selectedDistrict !== "ALL"
        ? normalizeDistrictName(this.selectedDistrict)
        : "";
    const hlDistNorm = this.highlightedDistrict ? normalizeDistrictName(this.highlightedDistrict) : "";

    if (features.length) {
      // Soft ambient silhouette shadow in vector mode
      if (isVector) {
        ctx.save();
        ctx.shadowColor = tokens.dark ? "rgba(0, 0, 0, 0.45)" : "rgba(15, 23, 43, 0.12)";
        ctx.shadowBlur = this.opts.compact ? 10 : 20;
        ctx.shadowOffsetY = this.opts.compact ? 4 : 8;
        ctx.beginPath();
        for (const feat of features) {
          const g = feat.geometry;
          if (!g) continue;
          if (g.type === "Polygon") this._tracePolygon(ctx, g.coordinates);
          else if (g.type === "MultiPolygon") {
            for (const poly of g.coordinates) this._tracePolygon(ctx, poly);
          }
        }
        ctx.fillStyle = tokens.dark ? "rgba(15, 23, 43, 0.55)" : "rgba(255, 255, 255, 0.65)";
        ctx.fill();
        ctx.restore();
      }

      for (const feat of features) {
        const fname = feat?.properties?.name || "";
        const norm = normalizeDistrictName(fname);
        const dm = this.districtMetrics.get(fname);
        const isHovered = this.hoveredDistrict && this.hoveredDistrict === fname;
        const isSelected =
          (selDistNorm && (norm === selDistNorm || (dm?.subLabels || []).some((s) => normalizeDistrictName(s) === selDistNorm))) ||
          (hlDistNorm && norm === hlDistNorm);

        ctx.beginPath();
        const g = feat.geometry;
        if (!g) continue;
        if (g.type === "Polygon") this._tracePolygon(ctx, g.coordinates);
        else if (g.type === "MultiPolygon") {
          for (const poly of g.coordinates) this._tracePolygon(ctx, poly);
        }

        if (isVector) {
          const fillAlpha = isHovered ? 0.54 : isSelected ? 0.48 : dm?.metricValue != null ? 0.34 : 0.16;
          ctx.fillStyle =
            dm?.metricValue != null
              ? this._colorForMetric(dm.metricValue, tokens, fillAlpha)
              : isSelected
                ? `rgba(${tokens.accentRgb}, ${tokens.dark ? 0.28 : 0.22})`
                : tokens.dark
                  ? "rgba(255, 255, 255, 0.05)"
                  : "rgba(255, 255, 255, 0.58)";
          ctx.fill();
        } else if (isSelected || isHovered) {
          ctx.fillStyle = `rgba(${tokens.accentRgb}, ${isHovered ? 0.2 : 0.13})`;
          ctx.fill();
        }

        ctx.lineJoin = "round";
        if (isSelected) {
          ctx.strokeStyle = tokens.accent;
          ctx.lineWidth = this.opts.compact ? 1.8 : 2.2;
        } else if (isHovered) {
          ctx.strokeStyle = tokens.river;
          ctx.lineWidth = 1.8;
        } else if (isVector) {
          ctx.strokeStyle = tokens.dark ? "rgba(255, 255, 255, 0.20)" : "rgba(15, 23, 43, 0.18)";
          ctx.lineWidth = 1.05;
        } else if (isSat) {
          ctx.strokeStyle = "rgba(255, 255, 255, 0.55)";
          ctx.lineWidth = 1.3;
        } else {
          ctx.strokeStyle = tokens.dark
            ? `rgba(${tokens.accentRgb}, 0.45)`
            : `rgba(${tokens.riverRgb}, 0.48)`;
          ctx.lineWidth = 1.3;
        }
        ctx.stroke();
      }

      // District labels (vector mode, or compact territory mode)
      if (isVector) {
        this._drawDistrictLabels(ctx, features, tokens);
      }
    }

    // Draw compound markers
    this._drawMarkers(ctx, tokens);

    // Draw compact cartographic scale bar
    if (!this.opts.compact || this.mode !== "vector") {
      this._drawScaleBar(ctx, tokens);
    }

    ctx.restore();
  }

  _drawGraticule(ctx, tokens) {
    const nw = this.unproject(0, 0);
    const se = this.unproject(this.width, this.height);
    const spanLng = Math.abs(se.lng - nw.lng);
    const step = spanLng > 2 ? 0.5 : spanLng > 0.8 ? 0.2 : spanLng > 0.3 ? 0.1 : 0.05;

    ctx.save();
    ctx.strokeStyle = tokens.dark ? "rgba(255, 255, 255, 0.045)" : "rgba(15, 23, 43, 0.045)";
    ctx.lineWidth = 1;
    ctx.beginPath();
    const startLng = Math.floor(Math.min(nw.lng, se.lng) / step) * step;
    const endLng = Math.ceil(Math.max(nw.lng, se.lng) / step) * step;
    for (let lng = startLng; lng <= endLng; lng += step) {
      const p = this.project(lng, this.center.lat);
      ctx.moveTo(Math.round(p.x) + 0.5, 0);
      ctx.lineTo(Math.round(p.x) + 0.5, this.height);
    }
    const startLat = Math.floor(Math.min(nw.lat, se.lat) / step) * step;
    const endLat = Math.ceil(Math.max(nw.lat, se.lat) / step) * step;
    for (let lat = startLat; lat <= endLat; lat += step) {
      const p = this.project(this.center.lng, lat);
      ctx.moveTo(0, Math.round(p.y) + 0.5);
      ctx.lineTo(this.width, Math.round(p.y) + 0.5);
    }
    ctx.stroke();
    ctx.restore();
  }

  _drawDistrictLabels(ctx, features, tokens) {
    const def = MAP_METRICS[this.metric] || MAP_METRICS.gross_yield;
    const placedBoxes = [];
    const fontSize = this.opts.compact ? 10 : 11.5;

    ctx.save();
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";

    // Draw districts with monitored data first so they win label space
    const sorted = features.slice().sort((a, b) => {
      const da = this.districtMetrics.get(a?.properties?.name || "");
      const db = this.districtMetrics.get(b?.properties?.name || "");
      return (db?.count || 0) - (da?.count || 0);
    });

    for (const feat of sorted) {
      const props = feat.properties || {};
      const fname = props.name || "";
      const coord = props.centroid || props.center;
      if (!Array.isArray(coord) || coord.length < 2) continue;
      const pt = this.project(coord[0], coord[1]);
      if (pt.x < 16 || pt.x > this.width - 16 || pt.y < 14 || pt.y > this.height - 14) continue;

      const dm = this.districtMetrics.get(fname);
      const hasVal = !this.opts.compact && dm && dm.metricValue != null;
      const boxW = Math.max(46, fname.length * fontSize + 10);
      const boxH = hasVal ? 28 : 16;
      const box = { x1: pt.x - boxW / 2, y1: pt.y - boxH / 2, x2: pt.x + boxW / 2, y2: pt.y + boxH / 2 };

      const collides = placedBoxes.some(
        (b) => !(box.x2 < b.x1 || box.x1 > b.x2 || box.y2 < b.y1 || box.y1 > b.y2)
      );
      if (collides) continue;
      placedBoxes.push(box);

      ctx.font = `${dm?.count ? "600" : "500"} ${fontSize}px "Segoe UI", "PingFang SC", sans-serif`;
      ctx.fillStyle = dm?.count ? tokens.ink : tokens.inkMuted;
      ctx.globalAlpha = dm?.count ? 0.92 : this.opts.compact ? 0.55 : 0.68;
      ctx.fillText(fname, pt.x, hasVal ? pt.y - 6 : pt.y);

      if (hasVal) {
        const valText =
          this.metric === "sale_unit"
            ? `${fmt(dm.metricValue / 10000, 2)}万/㎡`
            : `${fmt(dm.metricValue, def.digits, def.unit)}`;
        ctx.font = `600 10.5px "Segoe UI", "PingFang SC", sans-serif`;
        ctx.fillStyle = tokens.accent;
        ctx.globalAlpha = 0.95;
        ctx.fillText(valText, pt.x, pt.y + 8);
      }
    }
    ctx.restore();
  }

  _drawMarkers(ctx, tokens) {
    const def = MAP_METRICS[this.metric] || MAP_METRICS.gross_yield;
    const selDistNorm =
      this.selectedDistrict && this.selectedDistrict !== "ALL"
        ? normalizeDistrictName(this.selectedDistrict)
        : "";

    const projected = [];
    for (const comp of this.compounds) {
      const pt = this.project(comp.lng, comp.lat);
      if (pt.x < -30 || pt.x > this.width + 30 || pt.y < -30 || pt.y > this.height + 30) continue;
      const isFocused =
        comp.key === this.selectedCompoundKey ||
        (this.focusedCommunityId != null && comp.communityIds.includes(this.focusedCommunityId));
      const isHovered = this.hoveredCompound && this.hoveredCompound.key === comp.key;
      const inDistFilter =
        !selDistNorm || comp.districts.some((d) => normalizeDistrictName(d) === selDistNorm);
      projected.push({ comp, pt, isFocused, isHovered, inDistFilter });
    }

    // Z-order: dimmed -> normal -> hovered -> focused
    projected.sort((a, b) => {
      const rank = (x) => (x.isFocused ? 4 : x.isHovered ? 3 : x.inDistFilter ? 2 : 1);
      return rank(a) - rank(b);
    });

    this.renderedMarkers = projected;
    const now = performance.now();
    const labelBoxes = [];

    for (const item of projected) {
      const { comp, pt, isFocused, isHovered, inDistFilter } = item;
      const baseR = this.opts.compact
        ? isFocused
          ? 7
          : 3.6
        : isFocused
          ? 8.5
          : isHovered
            ? 7.5
            : comp.tracks.length > 1
              ? 6.4
              : 5.4;

      ctx.save();
      if (!inDistFilter && !isFocused && !isHovered) {
        ctx.globalAlpha = this.opts.compact ? 0.28 : 0.25;
      } else if (this.opts.compact && !isFocused && !isHovered) {
        ctx.globalAlpha = 0.62;
      }

      // Animated sonar pulse ring ONLY on the focused compound
      if (isFocused) {
        const phase = REDUCED_MOTION ? 0.35 : (now % 1800) / 1800;
        const pulseR = baseR + 4 + phase * (this.opts.compact ? 16 : 22);
        const pulseAlpha = (1 - phase) * 0.55;
        ctx.beginPath();
        ctx.arc(pt.x, pt.y, pulseR, 0, Math.PI * 2);
        ctx.fillStyle = `rgba(${tokens.accentRgb}, ${pulseAlpha * 0.35})`;
        ctx.fill();
        ctx.lineWidth = 1.6;
        ctx.strokeStyle = `rgba(${tokens.accentRgb}, ${pulseAlpha})`;
        ctx.stroke();
      }

      // Drop shadow for crisp separation over tiles & territory
      ctx.shadowColor = "rgba(0, 0, 0, 0.28)";
      ctx.shadowBlur = isFocused || isHovered ? 10 : 5;
      ctx.shadowOffsetY = 2;

      ctx.beginPath();
      ctx.arc(pt.x, pt.y, baseR, 0, Math.PI * 2);
      ctx.fillStyle = isFocused
        ? tokens.accent
        : this._markerColor(comp.metricValue, tokens);
      ctx.fill();

      ctx.shadowColor = "transparent";
      ctx.lineWidth = isFocused ? 2.5 : 1.8;
      ctx.strokeStyle = tokens.dark ? "#0f172b" : "#ffffff";
      ctx.stroke();

      // Multi-track ring badge
      if (!this.opts.compact && comp.tracks.length > 1) {
        ctx.fillStyle = tokens.dark ? "#0f172b" : "#ffffff";
        ctx.font = `700 8.5px "Segoe UI", sans-serif`;
        ctx.textAlign = "center";
        ctx.textBaseline = "middle";
        ctx.fillText(String(comp.tracks.length), pt.x, pt.y + 0.5);
      }
      ctx.restore();
    }

    // Draw floating callout pill for focused/hovered compound + zoomed-in smart labels
    const drawPillLabel = (pt, text, accentStyle) => {
      ctx.save();
      ctx.font = `${accentStyle ? "650 11.5px" : "550 10.5px"} "Segoe UI", "PingFang SC", sans-serif`;
      const tw = ctx.measureText(text).width;
      const padX = accentStyle ? 9 : 6;
      const boxW = tw + padX * 2;
      const boxH = accentStyle ? 22 : 18;
      const bx = Math.max(8, Math.min(this.width - boxW - 8, pt.x - boxW / 2));
      const by = pt.y - (accentStyle ? 34 : 26);
      const rect = { x1: bx, y1: by, x2: bx + boxW, y2: by + boxH };

      if (!accentStyle && labelBoxes.some((b) => !(rect.x2 < b.x1 - 4 || rect.x1 > b.x2 + 4 || rect.y2 < b.y1 - 3 || rect.y1 > b.y2 + 3))) {
        ctx.restore();
        return;
      }
      labelBoxes.push(rect);

      ctx.beginPath();
      const r = boxH / 2;
      ctx.roundRect(bx, by, boxW, boxH, r);
      ctx.fillStyle = accentStyle
        ? tokens.dark
          ? "rgba(15, 23, 43, 0.94)"
          : "rgba(15, 23, 43, 0.90)"
        : tokens.dark
          ? "rgba(15, 23, 43, 0.80)"
          : "rgba(255, 255, 255, 0.90)";
      ctx.shadowColor = "rgba(0, 0, 0, 0.22)";
      ctx.shadowBlur = 8;
      ctx.shadowOffsetY = 2;
      ctx.fill();
      ctx.shadowColor = "transparent";
      ctx.lineWidth = 1;
      ctx.strokeStyle = accentStyle
        ? tokens.accent
        : tokens.dark
          ? "rgba(255, 255, 255, 0.16)"
          : "rgba(15, 23, 43, 0.12)";
      ctx.stroke();

      ctx.fillStyle = accentStyle ? "#ffffff" : tokens.ink;
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillText(text, bx + boxW / 2, by + boxH / 2 + 0.5);
      ctx.restore();
    };

    for (const item of projected) {
      if (item.isFocused) {
        const focusedTrack =
          this.focusedCommunityId != null
            ? item.comp.tracks.find((t) => t.community.id === this.focusedCommunityId)
            : null;
        const valNum = focusedTrack ? def.getValue(focusedTrack) : item.comp.metricValue;
        const valTxt =
          valNum != null
            ? this.metric === "sale_unit"
              ? ` · ${fmt(valNum, 0)}元/㎡`
              : ` · ${fmt(valNum, def.digits, def.unit)}`
            : "";
        drawPillLabel(item.pt, `${item.comp.label}${valTxt}`, true);
      }
    }

    if (!this.opts.compact && (this.zoom >= 12.6 || projected.length <= 16)) {
      const labelCandidates = projected
        .filter((x) => !x.isFocused && x.inDistFilter)
        .sort((a, b) => Number(b.comp.metricValue ?? -1) - Number(a.comp.metricValue ?? -1))
        .slice(0, 26);
      for (const item of labelCandidates) {
        drawPillLabel(item.pt, item.comp.label, false);
      }
    }
  }

  _drawScaleBar(ctx, tokens) {
    const metersPerPx =
      (156543.03392 * Math.cos((this.center.lat * Math.PI) / 180)) / Math.pow(2, this.zoom);
    if (!Number.isFinite(metersPerPx) || metersPerPx <= 0) return;
    const { px, label } = niceScaleMeters(metersPerPx);
    const x = 14;
    const y = this.height - 12;

    ctx.save();
    if (this.mode !== "vector") {
      const boxW = Math.max(px, 38) + 14;
      ctx.beginPath();
      ctx.roundRect(x - 6, y - 20, boxW, 24, 7);
      ctx.fillStyle =
        this.mode === "satellite"
          ? "rgba(15, 23, 43, 0.62)"
          : tokens.dark
            ? "rgba(15, 23, 43, 0.78)"
            : "rgba(255, 255, 255, 0.84)";
      ctx.fill();
    }
    ctx.strokeStyle =
      this.mode === "satellite"
        ? "rgba(255, 255, 255, 0.90)"
        : tokens.dark
          ? "rgba(255, 255, 255, 0.72)"
          : "rgba(15, 23, 43, 0.62)";
    ctx.lineWidth = 1.6;
    ctx.beginPath();
    ctx.moveTo(x, y - 5);
    ctx.lineTo(x, y);
    ctx.lineTo(x + px, y);
    ctx.lineTo(x + px, y - 5);
    ctx.stroke();

    ctx.font = `600 10px "Segoe UI", sans-serif`;
    ctx.fillStyle = this.mode === "satellite" ? "#ffffff" : tokens.ink;
    ctx.textAlign = "left";
    ctx.textBaseline = "bottom";
    ctx.fillText(label, x + 2, y - 4);
    ctx.restore();
  }

  _hitTestMarker(px, py) {
    for (let i = this.renderedMarkers.length - 1; i >= 0; i--) {
      const m = this.renderedMarkers[i];
      const dx = px - m.pt.x;
      const dy = py - m.pt.y;
      const hitR = m.isFocused ? 13 : 10;
      if (dx * dx + dy * dy <= hitR * hitR) return m.comp;
    }
    return null;
  }

  _hitTestDistrict(px, py) {
    const features = this.geojson?.features || [];
    if (!features.length) return null;
    const { lng, lat } = this.unproject(px, py);
    for (const feat of features) {
      if (pointInFeature(lng, lat, feat)) {
        return feat?.properties?.name || null;
      }
    }
    return null;
  }

  _showTooltip(px, py, html) {
    if (!html || this.pickMode) {
      this.tooltip.classList.add("hidden");
      return;
    }
    this.tooltip.innerHTML = html;
    this.tooltip.classList.remove("hidden");
    const tipW = this.tooltip.offsetWidth || 180;
    const tipH = this.tooltip.offsetHeight || 54;
    const left = px + 14 + tipW > this.width - 8 ? Math.max(8, px - tipW - 12) : px + 14;
    const top = Math.max(8, Math.min(this.height - tipH - 8, py - tipH / 2));
    this.tooltip.style.transform = `translate3d(${Math.round(left)}px, ${Math.round(top)}px, 0)`;
  }

  _bindEvents() {
    this.canvas.addEventListener("pointerdown", (ev) => {
      if (ev.button !== 0) return;
      this.dragging = true;
      this.dragMoved = false;
      this.dragStart = { x: ev.clientX, y: ev.clientY };
      this.dragOriginCenter = { ...this.center };
      this.canvas.setPointerCapture(ev.pointerId);
      this.stage.classList.add("is-dragging");
    });

    this.canvas.addEventListener("pointermove", (ev) => {
      const rect = this.canvas.getBoundingClientRect();
      const px = ev.clientX - rect.left;
      const py = ev.clientY - rect.top;

      if (this.dragging && this.dragStart && this.dragOriginCenter) {
        const dx = ev.clientX - this.dragStart.x;
        const dy = ev.clientY - this.dragStart.y;
        if (Math.hypot(dx, dy) > 4) this.dragMoved = true;
        const scale = TILE_SIZE * Math.pow(2, this.zoom);
        const origW = lngLatToWorld(this.dragOriginCenter.lng, this.dragOriginCenter.lat);
        this.center = worldToLngLat(origW.x - dx / scale, origW.y - dy / scale);
        this.tooltip.classList.add("hidden");
        this.requestRender();
        return;
      }

      if (this.pickMode) {
        return;
      }

      const hitMarker = this._hitTestMarker(px, py);
      const hitDist = hitMarker ? null : this._hitTestDistrict(px, py);
      const changed =
        (this.hoveredCompound?.key || null) !== (hitMarker?.key || null) ||
        this.hoveredDistrict !== hitDist;
      this.hoveredCompound = hitMarker;
      this.hoveredDistrict = hitDist;
      this.canvas.style.cursor = hitMarker ? "pointer" : hitDist ? "pointer" : "grab";

      if (hitMarker) {
        const trackTag = hitMarker.tracks.length > 1 ? ` · ${hitMarker.tracks.length}条赛道` : "";
        this._showTooltip(
          px,
          py,
          `<div class="hv-tip-title">${escapeHtml(hitMarker.label)}</div>
           <div class="hv-tip-sub">${escapeHtml(hitMarker.district || hitMarker.city)}${trackTag}</div>
           <div class="hv-tip-row tabular">毛 <strong>${fmt(hitMarker.bestGross, 2, "%")}</strong> · 净 ${fmt(hitMarker.bestNet, 2, "%")} · 售 ${fmt(hitMarker.saleUnit, 0, "元/㎡")}</div>`
        );
      } else if (hitDist && !this.opts.compact) {
        const dm = this.districtMetrics.get(hitDist);
        const sub = dm?.subLabels?.length ? `（含${dm.subLabels.join("、")}）` : "";
        this._showTooltip(
          px,
          py,
          `<div class="hv-tip-title">${escapeHtml(hitDist)}${escapeHtml(sub)}</div>
           <div class="hv-tip-row tabular">${dm?.count ? `监控 ${dm.count} 项 · 毛中位 <strong>${fmt(dm.grossMedian, 2, "%")}</strong> · 售 ${fmt(dm.saleMedian, 0, "元/㎡")}` : "暂无监控小区"}</div>`
        );
      } else {
        this.tooltip.classList.add("hidden");
      }

      if (changed) this.requestRender();
    });

    const endDrag = (ev) => {
      if (!this.dragging) return;
      this.dragging = false;
      this.stage.classList.remove("is-dragging");
      try {
        this.canvas.releasePointerCapture(ev.pointerId);
      } catch {
      }
      if (!this.dragMoved) {
        const rect = this.canvas.getBoundingClientRect();
        const px = ev.clientX - rect.left;
        const py = ev.clientY - rect.top;
        if (this.pickMode && this.opts.onPickCoord) {
          const ll = this.unproject(px, py);
          this.opts.onPickCoord(ll);
          return;
        }
        const hitMarker = this._hitTestMarker(px, py);
        if (hitMarker && this.opts.onSelectCompound) {
          this.opts.onSelectCompound(hitMarker);
        } else if (!hitMarker && this.opts.onSelectDistrict) {
          const hitDist = this._hitTestDistrict(px, py);
          this.opts.onSelectDistrict(hitDist);
        }
      }
    };

    this.canvas.addEventListener("pointerup", endDrag);
    this.canvas.addEventListener("pointercancel", endDrag);
    this.canvas.addEventListener("pointerleave", () => {
      if (!this.dragging) {
        this.hoveredCompound = null;
        this.hoveredDistrict = null;
        this.tooltip.classList.add("hidden");
        this.requestRender();
      }
    });

    this.canvas.addEventListener(
      "wheel",
      (ev) => {
        ev.preventDefault();
        const rect = this.canvas.getBoundingClientRect();
        const anchor = { x: ev.clientX - rect.left, y: ev.clientY - rect.top };
        const step = ev.deltaY < 0 ? 0.65 : -0.65;
        this.zoomBy(step, anchor);
      },
      { passive: false }
    );

    this.canvas.addEventListener("dblclick", (ev) => {
      if (this.pickMode) return;
      const rect = this.canvas.getBoundingClientRect();
      this.zoomBy(1.1, { x: ev.clientX - rect.left, y: ev.clientY - rect.top });
    });
  }
}

// ============================================================================
// Controller State & Caching
// ============================================================================

const cityBoundaryCache = new Map();
const cityBoundaryInFlight = new Map();
const autoGeocodeAttempted = new Set();

let fullMapInstance = null;
let miniMapInstance = null;
let geocodePollTimer = null;
let pickTargetCommunity = null;
let lastFittedCity = null;

let mapHooks = {
  onSelectCommunity: null,
  onRefreshOverview: null,
  onSwitchToMap: null,
  onToggleDistrict: null,
};

function getAvailableCities() {
  const items = state.overview?.items || [];
  const counts = new Map();
  for (const it of items) {
    const c = (it.community.city || "福州").trim();
    counts.set(c, (counts.get(c) || 0) + 1);
  }
  return Array.from(counts.entries())
    .sort((a, b) => b[1] - a[1])
    .map(([city, count]) => ({ city, count }));
}

function getActiveMapCity() {
  const cities = getAvailableCities();
  if (!cities.length) return "福州";
  if (state.mapCity && cities.some((c) => c.city === state.mapCity)) {
    return state.mapCity;
  }
  const sel = getSelectedItem();
  if (sel && sel.community.city) {
    state.mapCity = sel.community.city;
    return state.mapCity;
  }
  state.mapCity = cities[0].city;
  return state.mapCity;
}

async function ensureCityBoundary(city) {
  const key = String(city || "").trim();
  if (!key) return null;
  if (cityBoundaryCache.has(key)) return cityBoundaryCache.get(key);
  if (cityBoundaryInFlight.has(key)) return cityBoundaryInFlight.get(key);

  const prom = api(`/api/geo/city?city=${encodeURIComponent(key)}`)
    .then((res) => {
      cityBoundaryCache.set(key, res);
      cityBoundaryInFlight.delete(key);
      return res;
    })
    .catch((err) => {
      cityBoundaryInFlight.delete(key);
      console.warn(`[home-viewer] city boundary fetch failed for ${key}:`, err);
      return null;
    });
  cityBoundaryInFlight.set(key, prom);
  return prom;
}

function patchLocalCommunity(updatedComm) {
  if (!updatedComm || !updatedComm.id || !state.overview?.items) return;
  const target = state.overview.items.find((x) => x.community.id === updatedComm.id);
  if (target) {
    target.community = { ...target.community, ...updatedComm };
  }
}

function getCityScopedItems(city) {
  const items = state.overview?.items || [];
  const q = ($("sidebarFilter")?.value || "").trim().toLowerCase();
  return items.filter((it) => {
    const c = it.community;
    if (c.city !== city) return false;
    if (!q) return true;
    return (
      c.display_name.toLowerCase().includes(q) ||
      (c.district || "").toLowerCase().includes(q) ||
      (c.search_keyword || "").toLowerCase().includes(q)
    );
  });
}

// ============================================================================
// Full City Map View (「城市地图」)
// ============================================================================

function ensureFullMapInstance() {
  if (fullMapInstance) return fullMapInstance;
  const host = $("cityMapViewport");
  if (!host) return null;
  fullMapInstance = new TerritoryMapCanvas(host, {
    compact: false,
    initialMode: state.mapLayer || "vector",
    initialMetric: state.mapMetric || "gross_yield",
    onSelectCompound: (comp) => {
      state.mapSelectedCompoundKey = comp.key;
      state.mapFocusCommunityId = comp.primaryId;
      fullMapInstance.setData({
        selectedCompoundKey: comp.key,
        focusedCommunityId: comp.primaryId,
      });
      renderMapInspectorCard(comp);
    },
    onSelectDistrict: (distName) => {
      fullMapInstance.highlightedDistrict =
        fullMapInstance.highlightedDistrict === distName ? null : distName;
      fullMapInstance.requestRender();
      if (!distName) {
        closeMapInspectorCard();
      }
    },
    onPickCoord: async ({ lng, lat }) => {
      await finishManualPinPick(lng, lat);
    },
  });
  return fullMapInstance;
}

function renderMapCitySelector(activeCity) {
  const sel = $("mapCitySelect");
  if (!sel) return;
  const cities = getAvailableCities();
  sel.innerHTML = cities
    .map(
      (c) =>
        `<option value="${escapeHtml(c.city)}" ${c.city === activeCity ? "selected" : ""}>${escapeHtml(c.city)} (${c.count})</option>`
    )
    .join("");
}

function closeMapInspectorCard() {
  state.mapSelectedCompoundKey = null;
  const card = $("mapCompoundCard");
  if (card) card.classList.add("hidden");
  if (fullMapInstance) {
    fullMapInstance.setData({ selectedCompoundKey: null, focusedCommunityId: null });
  }
}

function renderMapInspectorCard(comp) {
  const card = $("mapCompoundCard");
  if (!card || !comp) return;
  const city = getActiveMapCity();
  const boundary = cityBoundaryCache.get(city);
  let distCenterTxt = "";
  if (boundary?.center && Array.isArray(boundary.center) && boundary.center.length === 2) {
    const km = haversineKm(comp.lat, comp.lng, boundary.center[1], boundary.center[0]);
    distCenterTxt = ` · 距市中心 ${fmt(km, 1, " km")}`;
  }
  const amapUrl = buildAmapExternalUrl(comp.lng, comp.lat, comp.label);
  const subParts = dedupLabels([comp.district || comp.city, comp.bizcircle, comp.address]).join(" · ");

  const tracksHtml = comp.tracks
    .map((it) => {
      const c = it.community;
      const s = it.latest || {};
      const ins = it.insights_summary || {};
      const gradeHtml = ins.grade
        ? `<span class="grade-pill ${assetGradeClass(ins.grade)}" style="font-size:10.5px;padding:1px 6px">${escapeHtml(ins.grade)}</span>`
        : "";
      return `<button type="button" class="map-track-row" data-map-open-cid="${c.id}">
        <div class="map-track-left">
          <span class="map-track-name">${escapeHtml(c.display_name)}</span>
          ${gradeHtml}
        </div>
        <div class="map-track-right tabular">
          <strong style="color:var(--accent)">${fmt(s.annual_yield_pct, 2, "%")}</strong>
          <span>净 ${fmt(s.net_annual_yield_pct, 2, "%")}</span>
          <span>售 ${fmt(s.sale_unit_median, 0)}</span>
        </div>
      </button>`;
    })
    .join("");

  card.innerHTML = `
    <div class="map-card-head">
      <div>
        <div class="map-card-title">${escapeHtml(comp.label)}</div>
        <div class="map-card-sub">${escapeHtml(subParts || `${comp.city} · 已定位`)}${escapeHtml(distCenterTxt)}</div>
      </div>
      <button type="button" class="icon-close map-card-close" id="btnCloseMapCard" aria-label="关闭">×</button>
    </div>
    <div class="map-card-tracks">${tracksHtml}</div>
    <div class="map-card-actions">
      <button type="button" class="btn btn-liquid-primary btn-xs" data-map-open-cid="${comp.primaryId}">查看单盘研报 →</button>
      <a class="btn btn-glass btn-xs" data-external-link href="${escapeHtml(amapUrl)}" target="_blank" rel="noopener noreferrer">高德地图 ↗</a>
      <button type="button" class="btn btn-ghost btn-xs" id="btnMapPickFromCard" data-pick-cid="${comp.primaryId}">校正位置</button>
    </div>
  `;
  card.classList.remove("hidden");

  const closeBtn = $("btnCloseMapCard");
  if (closeBtn) closeBtn.addEventListener("click", closeMapInspectorCard);

  card.querySelectorAll("[data-map-open-cid]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const cid = Number(btn.dataset.mapOpenCid);
      if (cid && mapHooks.onSelectCommunity) mapHooks.onSelectCommunity(cid);
    });
  });

  const pickBtn = $("btnMapPickFromCard");
  if (pickBtn) {
    pickBtn.addEventListener("click", () => {
      const cid = Number(pickBtn.dataset.pickCid);
      const item = state.overview?.items?.find((x) => x.community.id === cid);
      if (item) startManualPinPick(item.community);
    });
  }
}

function startManualPinPick(comm) {
  if (!comm || !comm.id) return;
  pickTargetCommunity = comm;
  const inst = ensureFullMapInstance();
  if (inst) inst.setPickMode(true);
  const banner = $("mapPickBanner");
  if (banner) {
    $("mapPickBannerText").textContent = `点击地图上的准确位置以标定「${comm.display_name}」坐标（按 Esc 取消）`;
    banner.classList.remove("hidden");
  }
}

export function cancelManualPinPick() {
  pickTargetCommunity = null;
  if (fullMapInstance) fullMapInstance.setPickMode(false);
  const banner = $("mapPickBanner");
  if (banner) banner.classList.add("hidden");
}

async function finishManualPinPick(lng, lat) {
  const comm = pickTargetCommunity;
  cancelManualPinPick();
  if (!comm || !comm.id) return;
  if (!isValidChinaCoord(lat, lng)) {
    showToast("点击位置超出国内有效坐标范围，请重新标定");
    return;
  }
  try {
    const res = await api(`/api/communities/${comm.id}`, {
      method: "PATCH",
      body: JSON.stringify({
        latitude: Number(lat.toFixed(6)),
        longitude: Number(lng.toFixed(6)),
        geo_source: "manual",
      }),
    });
    if (res?.community) patchLocalCommunity(res.community);
    showToast(`已手动标定「${comm.display_name}」坐标 (${lng.toFixed(4)}, ${lat.toFixed(4)})`);
    renderCityMapView({ refit: false });
    renderDetailLocationCard();
  } catch (err) {
    showToast(`保存手动坐标失败：${err.message}`);
  }
}

function renderMapUnlocatedPopover(unlocatedItems) {
  const pop = $("mapUnlocatedPopover");
  if (!pop) return;
  if (!unlocatedItems.length) {
    pop.classList.add("hidden");
    return;
  }
  pop.innerHTML = `
    <div class="map-unloc-head">
      <strong>待精确定位小区（${unlocatedItems.length} 项）</strong>
      <button type="button" class="icon-close" id="btnCloseUnlocPop" aria-label="关闭">×</button>
    </div>
    <p class="map-unloc-desc">点击单个小区立即自动定位，或点击「手动标点」直接在地图上点选位置。</p>
    <div class="map-unloc-list">
      ${unlocatedItems
        .slice(0, 60)
        .map(
          (it) => `<div class="map-unloc-row">
            <div class="map-unloc-info">
              <span>${escapeHtml(it.community.display_name)}</span>
              <small>${escapeHtml(it.community.district || it.community.city)}</small>
            </div>
            <div class="map-unloc-btns">
              <button type="button" class="btn btn-glass btn-xs" data-geo-one="${it.community.id}">自动定位</button>
              <button type="button" class="btn btn-ghost btn-xs" data-pick-one="${it.community.id}">手动标点</button>
            </div>
          </div>`
        )
        .join("")}
    </div>
  `;
  const closeBtn = $("btnCloseUnlocPop");
  if (closeBtn) closeBtn.addEventListener("click", () => pop.classList.add("hidden"));

  pop.querySelectorAll("[data-geo-one]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const cid = Number(btn.dataset.geoOne);
      btn.disabled = true;
      btn.textContent = "定位中…";
      await triggerSingleGeocode(cid, true);
      renderCityMapView({ refit: false });
    });
  });
  pop.querySelectorAll("[data-pick-one]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const cid = Number(btn.dataset.pickOne);
      const it = state.overview?.items?.find((x) => x.community.id === cid);
      pop.classList.add("hidden");
      if (it) startManualPinPick(it.community);
    });
  });
}

function updateGeocodeHud(geocodeState, unlocatedCount) {
  const btn = $("btnBatchGeocode");
  const pill = $("mapUnlocatedBtn");
  const running = Boolean(geocodeState && geocodeState.running);

  if (btn) {
    if (running) {
      btn.disabled = true;
      btn.textContent = `定位中 ${geocodeState.completed}/${geocodeState.total || "…"}`;
      btn.classList.remove("hidden");
    } else if (unlocatedCount > 0) {
      btn.disabled = false;
      btn.textContent = `自动补全坐标 (${unlocatedCount})`;
      btn.classList.remove("hidden");
    } else {
      btn.classList.add("hidden");
    }
  }
  if (pill) {
    pill.textContent = `待定位 ${unlocatedCount}`;
    pill.classList.toggle("hidden", unlocatedCount === 0);
  }
}

export async function renderCityMapView({
  refit = false,
  focusCommunityId = null,
  focusDistrict = null,
  _retried = false,
} = {}) {
  const ov = state.overview;
  if (!ov) return;
  const inst = ensureFullMapInstance();
  if (!inst) return;

  const city = getActiveMapCity();
  renderMapCitySelector(city);

  const cityItems = getCityScopedItems(city);
  const allCityItems = (ov.items || []).filter((it) => it.community.city === city);
  const locatedItems = allCityItems.filter((it) => extractCommunityLocation(it).hasCoords);
  const unlocatedItems = allCityItems.filter((it) => !extractCommunityLocation(it).hasCoords);

  const statusText = $("mapCityStatusText");
  if (statusText) {
    statusText.textContent = `${city} · 正在加载城市版图…`;
  }

  const boundary = await ensureCityBoundary(city);
  const geojson = boundary?.geojson || null;
  const cityCenter = boundary?.center || null;

  const compounds = groupMapCompounds(cityItems, state.mapMetric || "gross_yield");
  const districtSummary = (ov.district_summary || []).filter((d) => d.city === city);
  const districtMetrics = buildDistrictMetricMap(
    geojson,
    allCityItems,
    districtSummary,
    state.mapMetric || "gross_yield"
  );

  if (focusCommunityId != null) {
    state.mapFocusCommunityId = focusCommunityId;
    const hit = compounds.find((c) => c.communityIds.includes(focusCommunityId));
    state.mapSelectedCompoundKey = hit ? hit.key : null;
  }

  inst.resize();
  inst.setMode(state.mapLayer || "vector");
  inst.setData({
    geojson,
    cityCenter,
    compounds,
    districtMetrics,
    metric: state.mapMetric || "gross_yield",
    selectedDistrict: state.selectedDistrict || "ALL",
    selectedCompoundKey: state.mapSelectedCompoundKey,
    focusedCommunityId: state.mapFocusCommunityId,
  });

  if (statusText) {
    const featCount = geojson?.features?.length || 0;
    const distPart = featCount ? `${featCount} 个行政区县 · ` : "";
    statusText.textContent = `${city}版图 · ${distPart}已定位 ${locatedItems.length}/${allCityItems.length} 项`;
  }

  const legendEl = $("mapLegendLabel");
  if (legendEl) {
    const def = MAP_METRICS[state.mapMetric || "gross_yield"] || MAP_METRICS.gross_yield;
    const [lo, hi] = inst.metricDomain;
    const fmtVal = (v) => (state.mapMetric === "sale_unit" ? `${fmt(v / 10000, 1)}万` : fmt(v, def.digits, def.unit));
    legendEl.textContent = `${def.label}：${fmtVal(lo)} → ${fmtVal(hi)}`;
  }

  updateGeocodeHud(state.geocodeState, unlocatedItems.length);
  if (!$("mapUnlocatedPopover")?.classList.contains("hidden")) {
    renderMapUnlocatedPopover(unlocatedItems);
  }

  // Framing logic
  if (focusCommunityId != null) {
    const hit = compounds.find((c) => c.communityIds.includes(focusCommunityId));
    if (hit) {
      inst.focusCoord(hit.lng, hit.lat, state.mapLayer === "vector" ? 12.6 : 15.0);
      renderMapInspectorCard(hit);
    } else {
      inst.fitCity();
      const targetItem = allCityItems.find((x) => x.community.id === focusCommunityId);
      if (targetItem && !_retried) {
        showToast(`正在为「${targetItem.community.display_name}」自动检索精确坐标…`);
        const ok = await triggerSingleGeocode(focusCommunityId, false);
        if (ok) {
          renderCityMapView({ refit: false, focusCommunityId, _retried: true });
          return;
        }
      }
    }
  } else if (focusDistrict) {
    focusMapOnDistrict(focusDistrict);
  } else if (refit || lastFittedCity !== city) {
    lastFittedCity = city;
    inst.fitCity();
  }

  if (state.mapSelectedCompoundKey) {
    const activeComp = compounds.find((c) => c.key === state.mapSelectedCompoundKey);
    if (activeComp) renderMapInspectorCard(activeComp);
    else closeMapInspectorCard();
  }

  inst.resize();
  requestAnimationFrame(() => {
    inst.resize();
    if (refit && !focusCommunityId && !focusDistrict) inst.fitCity();
  });
  updateGlider("mapMetricTabs");
  updateGlider("mapLayerTabs");
}

function focusMapOnDistrict(distName) {
  const inst = ensureFullMapInstance();
  if (!inst) return;
  const norm = normalizeDistrictName(distName);
  const matchingComps = inst.compounds.filter((c) =>
    c.districts.some((d) => normalizeDistrictName(d) === norm)
  );
  const matchingFeat = (inst.geojson?.features || []).find(
    (f) => normalizeDistrictName(f?.properties?.name || "") === norm
  );
  if (matchingFeat) {
    const b = computeGeoJsonBounds({ features: [matchingFeat] });
    if (b) {
      inst.highlightedDistrict = matchingFeat.properties.name;
      inst.fitBounds(b, 50, 13.8);
      return;
    }
  }
  if (matchingComps.length) {
    inst.fitPoints(matchingComps, 64, 14.2);
  } else {
    inst.fitCity();
  }
}

// ============================================================================
// Single Community Detail View Mini-Map & Location Card
// ============================================================================

function ensureMiniMapInstance() {
  if (miniMapInstance) return miniMapInstance;
  const host = $("detailMiniMapViewport");
  if (!host) return null;
  miniMapInstance = new TerritoryMapCanvas(host, {
    compact: true,
    initialMode: state.detailMapMode || "vector",
    initialMetric: "gross_yield",
    onSelectCompound: (comp) => {
      if (comp.primaryId && comp.primaryId !== state.selectedId && mapHooks.onSelectCommunity) {
        mapHooks.onSelectCommunity(comp.primaryId);
      }
    },
  });
  return miniMapInstance;
}

async function triggerSingleGeocode(communityId, force = false) {
  try {
    const res = await api("/api/geo/geocode", {
      method: "POST",
      body: JSON.stringify({ community_id: communityId, force }),
    });
    if (res?.community) {
      patchLocalCommunity(res.community);
    }
    if (res?.ok && res?.resolved) {
      const srcLabel =
        res.source === "xingfuli"
          ? "幸福里"
          : res.source === "nominatim"
            ? "OSM"
            : res.source === "sibling"
              ? "同小区复用"
              : res.source || "自动";
      showToast(`已定位「${res.community?.display_name || "该小区"}」（来源：${srcLabel}）`);
      return true;
    }
    if (!res?.ok && force && res?.message) {
      showToast(res.message);
    }
    return Boolean(res?.ok);
  } catch (err) {
    if (force) showToast(`定位失败：${err.message}`);
    return false;
  }
}

export async function renderDetailLocationCard() {
  const item = getSelectedItem();
  const factsBox = $("detailLocationFacts");
  if (!item || !factsBox) return;

  const c = item.community;
  const loc = extractCommunityLocation(item);
  const inst = ensureMiniMapInstance();

  const city = c.city || "福州";
  const allCityItems = (state.overview?.items || []).filter((it) => it.community.city === city);
  const boundary = await ensureCityBoundary(city);
  if (state.selectedId !== c.id) return;

  const geojson = boundary?.geojson || null;
  const cityCenter = boundary?.center || null;
  const compounds = groupMapCompounds(allCityItems, "gross_yield");
  const districtSummary = (state.overview?.district_summary || []).filter((d) => d.city === city);
  const districtMetrics = buildDistrictMetricMap(geojson, allCityItems, districtSummary, "gross_yield");
  const activeComp = compounds.find((comp) => comp.communityIds.includes(c.id)) || null;

  const miniMode = state.detailMapMode === "street" && loc.hasCoords ? "street" : "vector";
  if (inst) {
    inst.resize();
    inst.setMode(miniMode);
    inst.setData({
      geojson,
      cityCenter,
      compounds,
      districtMetrics,
      metric: "gross_yield",
      selectedDistrict: c.district || "ALL",
      selectedCompoundKey: activeComp?.key || null,
      focusedCommunityId: c.id,
    });
    if (miniMode === "street" && loc.hasCoords) {
      inst.focusCoord(loc.lng, loc.lat, 15.2);
    } else {
      inst.fitCity(10);
    }
  }

  // Distance to city center & nearest monitored neighbors
  let distCenterStr = "—";
  if (loc.hasCoords && Array.isArray(cityCenter) && cityCenter.length === 2) {
    const km = haversineKm(loc.lat, loc.lng, cityCenter[1], cityCenter[0]);
    distCenterStr = `距市中心约 ${fmt(km, 1, " km")}`;
  }

  const neighbors = loc.hasCoords ? findNearestCompounds(item, allCityItems, 3) : [];
  const srcLabelMap = {
    xingfuli: "幸福里 GCJ-02",
    nominatim: "OSM 转换 GCJ-02",
    manual: "手动标定 GCJ-02",
    sibling: "同小区共享坐标",
  };
  const coordTxt = loc.hasCoords
    ? `${loc.lng.toFixed(4)}°E, ${loc.lat.toFixed(4)}°N`
    : "正在解析精确坐标…";
  const srcBadge = loc.hasCoords
    ? `<span class="tag-pill tag-ok" style="font-size:10.5px">${escapeHtml(srcLabelMap[loc.geoSource] || "GCJ-02")}</span>`
    : '<span class="tag-pill tag-muted" style="font-size:10.5px">待定位</span>';

  const amapUrl = loc.hasCoords ? buildAmapExternalUrl(loc.lng, loc.lat, c.display_name) : "";
  const regionStr = dedupLabels([c.province, c.city, c.district, loc.bizcircle]).join(" · ");

  const neighborsHtml = neighbors.length
    ? `<div class="loc-neighbors">
        <span class="loc-neighbors-head">附近已监控小区（直线距离）</span>
        <div class="loc-neighbor-list">
          ${neighbors
            .map(
              (n) => `<button type="button" class="loc-neighbor-chip" data-loc-open-cid="${n.communityId}">
                <span class="loc-nb-name">${escapeHtml(n.name)}</span>
                <span class="loc-nb-meta tabular">${fmt(n.distanceKm, 1, "km")} · 毛 ${fmt(n.grossYield, 2, "%")}</span>
              </button>`
            )
            .join("")}
        </div>
      </div>`
    : "";

  factsBox.innerHTML = `
    <div class="loc-fact-rows">
      <div class="loc-fact-item">
        <span>行政区划与板块</span>
        <strong>${escapeHtml(regionStr || "—")}</strong>
      </div>
      <div class="loc-fact-item">
        <span>详细地址</span>
        <strong>${escapeHtml(loc.address || "暂无公开门牌地址")}</strong>
      </div>
      <div class="loc-fact-item">
        <span>坐标与空间参考</span>
        <strong class="tabular">${escapeHtml(coordTxt)} ${srcBadge}</strong>
        <small>${escapeHtml(distCenterStr)}${geojson?.features?.length ? ` · ${escapeHtml(city)}共 ${geojson.features.length} 个区县` : ""}</small>
      </div>
    </div>
    ${neighborsHtml}
    <div class="loc-fact-actions">
      <button type="button" class="btn btn-liquid-primary btn-xs" id="btnDetailOpenFullMap">在全城地图中查看 →</button>
      ${amapUrl ? `<a class="btn btn-glass btn-xs" data-external-link href="${escapeHtml(amapUrl)}" target="_blank" rel="noopener noreferrer">高德地图 ↗</a>` : ""}
      <button type="button" class="btn btn-ghost btn-xs" id="btnDetailRelocate">${loc.hasCoords ? "刷新定位" : "立即定位"}</button>
      <button type="button" class="btn btn-ghost btn-xs" id="btnDetailManualPin">手动标点</button>
    </div>
  `;

  factsBox.querySelectorAll("[data-loc-open-cid]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const cid = Number(btn.dataset.locOpenCid);
      if (cid && mapHooks.onSelectCommunity) mapHooks.onSelectCommunity(cid);
    });
  });

  if ($("btnDetailOpenFullMap")) {
    $("btnDetailOpenFullMap").addEventListener("click", () => {
      openCommunityOnMap(c.id);
    });
  }
  if ($("btnDetailRelocate")) {
    $("btnDetailRelocate").addEventListener("click", async () => {
      const btn = $("btnDetailRelocate");
      btn.disabled = true;
      btn.textContent = "定位中…";
      await triggerSingleGeocode(c.id, true);
      renderDetailLocationCard();
    });
  }
  if ($("btnDetailManualPin")) {
    $("btnDetailManualPin").addEventListener("click", () => {
      openCommunityOnMap(c.id, { pickManual: true });
    });
  }

  const miniModeTabs = $("detailMiniMapTabs");
  if (miniModeTabs) {
    miniModeTabs.querySelectorAll(".seg-btn").forEach((b) => {
      const active = b.dataset.dmap === miniMode;
      b.classList.toggle("active", active);
      b.setAttribute("aria-selected", String(active));
    });
    updateGlider("detailMiniMapTabs");
  }

  // Seamless one-time automatic background geocoding for an unlocated community on first open
  if (!loc.hasCoords && !autoGeocodeAttempted.has(c.id)) {
    autoGeocodeAttempted.add(c.id);
    triggerSingleGeocode(c.id, false).then((ok) => {
      if (ok && state.selectedId === c.id) {
        renderDetailLocationCard();
      }
    });
  }
}

// ============================================================================
// Batch Geocode Polling & Public Jump Helpers
// ============================================================================

function startGeocodePolling() {
  if (geocodePollTimer) return;
  let lastUpdated = Number(state.geocodeState?.updated_count || 0);
  geocodePollTimer = setInterval(async () => {
    try {
      const st = await api("/api/geo/geocode-status");
      state.geocodeState = st;
      if (!st.running) {
        clearInterval(geocodePollTimer);
        geocodePollTimer = null;
        if (mapHooks.onRefreshOverview) {
          await mapHooks.onRefreshOverview(true);
        }
        if (state.viewMode === "map") {
          renderCityMapView({ refit: false });
        } else if (state.viewMode === "detail") {
          renderDetailLocationCard();
        }
        showToast(st.current_item || "批量坐标补全完成");
      } else {
        const curCity = getActiveMapCity();
        const unlocCount = (state.overview?.items || []).filter(
          (it) => it.community.city === curCity && !extractCommunityLocation(it).hasCoords
        ).length;
        updateGeocodeHud(st, Math.max(0, unlocCount - (st.succeeded || 0)));
        if (Number(st.updated_count || 0) > lastUpdated + 2) {
          lastUpdated = Number(st.updated_count || 0);
          if (mapHooks.onRefreshOverview) {
            await mapHooks.onRefreshOverview(true);
          }
        }
      }
    } catch {
      clearInterval(geocodePollTimer);
      geocodePollTimer = null;
    }
  }, 1600);
}

export function syncGeocodeStateFromOverview(gs) {
  if (!gs) return;
  state.geocodeState = gs;
  if (gs.running) startGeocodePolling();
}

export function openCommunityOnMap(communityId, { pickManual = false } = {}) {
  const item = state.overview?.items?.find((x) => x.community.id === communityId);
  if (!item) return;
  state.mapCity = item.community.city || "福州";
  state.mapFocusCommunityId = communityId;
  if (mapHooks.onSwitchToMap) {
    mapHooks.onSwitchToMap();
  }
  renderCityMapView({ refit: false, focusCommunityId: communityId }).then(() => {
    if (pickManual) {
      startManualPinPick(item.community);
    }
  });
}

export function openDistrictOnMap(city, district) {
  if (city) state.mapCity = city;
  if (mapHooks.onSwitchToMap) {
    mapHooks.onSwitchToMap();
  }
  renderCityMapView({ refit: false, focusDistrict: district });
}

export function redrawMapsForTheme() {
  if (fullMapInstance) fullMapInstance.requestRender();
  if (miniMapInstance) miniMapInstance.requestRender();
}

export function clearRenderedMapTiles() {
  if (fullMapInstance) {
    fullMapInstance._clearTiles();
    fullMapInstance.requestRender();
  }
  if (miniMapInstance) {
    miniMapInstance._clearTiles();
    miniMapInstance.requestRender();
  }
}

export function bindMapEvents({
  onSelectCommunity,
  onRefreshOverview,
  onSwitchToMap,
  onToggleDistrict,
} = {}) {
  mapHooks = {
    onSelectCommunity: onSelectCommunity || null,
    onRefreshOverview: onRefreshOverview || null,
    onSwitchToMap: onSwitchToMap || null,
    onToggleDistrict: onToggleDistrict || null,
  };

  if ($("mapCitySelect")) {
    $("mapCitySelect").addEventListener("change", (ev) => {
      state.mapCity = ev.target.value;
      closeMapInspectorCard();
      renderCityMapView({ refit: true });
    });
  }

  const metricTabs = $("mapMetricTabs");
  if (metricTabs) {
    metricTabs.querySelectorAll(".seg-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        metricTabs.querySelectorAll(".seg-btn").forEach((b) => {
          const active = b === btn;
          b.classList.toggle("active", active);
          b.setAttribute("aria-selected", String(active));
        });
        state.mapMetric = btn.dataset.mapmetric || "gross_yield";
        updateGlider("mapMetricTabs");
        renderCityMapView({ refit: false });
      });
    });
  }

  const layerTabs = $("mapLayerTabs");
  if (layerTabs) {
    layerTabs.querySelectorAll(".seg-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        layerTabs.querySelectorAll(".seg-btn").forEach((b) => {
          const active = b === btn;
          b.classList.toggle("active", active);
          b.setAttribute("aria-selected", String(active));
        });
        state.mapLayer = btn.dataset.maplayer || "vector";
        requestAnimationFrame(() => updateGlider("mapLayerTabs"));
        if (fullMapInstance) fullMapInstance.setMode(state.mapLayer);
      });
    });
  }

  const miniTabs = $("detailMiniMapTabs");
  if (miniTabs) {
    miniTabs.querySelectorAll(".seg-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        const nextMode = btn.dataset.dmap || "vector";
        const item = getSelectedItem();
        if (nextMode === "street" && item && !extractCommunityLocation(item).hasCoords) {
          showToast("请先等待该小区坐标解析完成，即可查看周边街道");
          return;
        }
        state.detailMapMode = nextMode;
        miniTabs.querySelectorAll(".seg-btn").forEach((b) => {
          const active = b === btn;
          b.classList.toggle("active", active);
          b.setAttribute("aria-selected", String(active));
        });
        updateGlider("detailMiniMapTabs");
        renderDetailLocationCard();
      });
    });
  }

  if ($("btnMapFitCity")) {
    $("btnMapFitCity").addEventListener("click", () => {
      if (fullMapInstance) fullMapInstance.fitCity();
    });
  }
  if ($("btnMapFitCore")) {
    $("btnMapFitCore").addEventListener("click", () => {
      if (fullMapInstance) {
        const pts = fullMapInstance.compounds;
        if (pts.length) fullMapInstance.fitPoints(pts, 64, 14.0);
        else showToast("当前城市暂无已定位小区，请先自动补全坐标");
      }
    });
  }
  if ($("btnMapZoomIn")) {
    $("btnMapZoomIn").addEventListener("click", () => fullMapInstance?.zoomBy(0.9));
  }
  if ($("btnMapZoomOut")) {
    $("btnMapZoomOut").addEventListener("click", () => fullMapInstance?.zoomBy(-0.9));
  }

  if ($("btnBatchGeocode")) {
    $("btnBatchGeocode").addEventListener("click", async () => {
      const city = getActiveMapCity();
      try {
        const res = await api("/api/geo/geocode-batch", {
          method: "POST",
          body: JSON.stringify({ city, force: false }),
        });
        state.geocodeState = res.geocode_state;
        if (res.started) {
          startGeocodePolling();
          showToast(`已启动「${city}」小区坐标后台补全，定位结果将实时上屏`);
        } else {
          showToast("坐标补全任务正在后台运行中");
        }
        renderCityMapView({ refit: false });
      } catch (err) {
        showToast(`启动批量定位失败：${err.message}`);
      }
    });
  }

  if ($("mapUnlocatedBtn")) {
    $("mapUnlocatedBtn").addEventListener("click", () => {
      const pop = $("mapUnlocatedPopover");
      if (!pop) return;
      if (!pop.classList.contains("hidden")) {
        pop.classList.add("hidden");
        return;
      }
      const city = getActiveMapCity();
      const unlocated = (state.overview?.items || []).filter(
        (it) => it.community.city === city && !extractCommunityLocation(it).hasCoords
      );
      renderMapUnlocatedPopover(unlocated);
      pop.classList.remove("hidden");
    });
  }

  if ($("btnCancelMapPick")) {
    $("btnCancelMapPick").addEventListener("click", cancelManualPinPick);
  }
}
