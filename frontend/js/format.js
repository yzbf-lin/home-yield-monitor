export const APP_VERSION_FALLBACK = "0.4.0";

export const THEME_PALETTES = [
  {
    id: "tailwind-emerald",
    name: "翡翠青蓝",
    short: "翡翠青",
    source: "Tailwind CSS v4",
    lightSwatches: ["#059669", "#0284c7", "#f1f5f9"],
    darkSwatches: ["#34d399", "#38bdf8", "#0f172b"],
  },
  {
    id: "apple-liquid",
    name: "苹果流光",
    short: "苹果蓝",
    source: "Apple HIG",
    lightSwatches: ["#007aff", "#5856d6", "#eef2f7"],
    darkSwatches: ["#0a84ff", "#bf5af2", "#161a24"],
  },
  {
    id: "stripe-blurple",
    name: "科技靛紫",
    short: "Stripe 紫",
    source: "Stripe Design",
    lightSwatches: ["#635bff", "#00d4aa", "#f6f9fc"],
    darkSwatches: ["#9590ff", "#00d4aa", "#0a2540"],
  },
  {
    id: "catppuccin",
    name: "拿铁 · 摩卡",
    short: "Catppuccin",
    source: "Catppuccin",
    lightSwatches: ["#8839ef", "#179299", "#eff1f5"],
    darkSwatches: ["#cba6f7", "#94e2d5", "#1e1e2e"],
  },
  {
    id: "nord",
    name: "北欧极光",
    short: "Nord 极光",
    source: "Nord Theme",
    lightSwatches: ["#5e81ac", "#88c0d0", "#eceff4"],
    darkSwatches: ["#88c0d0", "#a3be8c", "#2e3440"],
  },
  {
    id: "rose-pine",
    name: "玫瑰松韵",
    short: "Rosé Pine",
    source: "Rosé Pine",
    lightSwatches: ["#b4637a", "#286983", "#faf4ed"],
    darkSwatches: ["#eb6f92", "#9ccfd8", "#191724"],
  },
];

export const THEME_CHROME_COLORS =
  (typeof window !== "undefined" && window.__HV_THEME_CHROME) || {};

export const MODAL_IDS = [
  "addModal",
  "editModal",
  "scheduleModal",
  "desktopModal",
  "sourceModal",
  "installUpdateModal",
];

export const DEFAULT_SOURCE_PRIORITY = [
  "beike",
  "xingfuli",
  "fang",
  "917fc",
  "5i5j",
  "anjuke",
  "wuba",
];

export const MARKET_SCOPE_ORDER = ["鼓楼区", "台江区", "仓山区", "晋安区", "高新区", "全城"];

export const SEGMENT_LABELS = {
  all: "全部房源",
  apartment: "公寓 / SOHO",
  residential: "普通住宅",
  villa: "别墅",
};

export const SOURCE_LABELS = {
  fang: "房天下",
  fang_esf: "房天下",
  fang_zu: "房天下",
  fang_zf: "房天下",
  xingfuli: "幸福里",
  xingfuli_esf: "幸福里",
  xingfuli_zu: "幸福里",
  "917fc": "917房产网",
  "917fc_esf": "917房产网",
  "917fc_zu": "917房产网",
  "5i5j": "我爱我家",
  "5i5j_esf": "我爱我家",
  "5i5j_zu": "我爱我家",
  beike: "贝壳找房",
  beike_esf: "贝壳找房",
  beike_zu: "贝壳找房",
  anjuke: "安居客",
  anjuke_esf: "安居客",
  anjuke_zu: "安居客",
  wuba: "58同城",
  wuba_esf: "58同城",
  wuba_zu: "58同城",
  lianjia: "链家",
  "lianjia+beike": "链家/贝壳",
  lianjia_beike: "链家/贝壳",
};

export const STRATEGY_LABELS = {
  core_first: "双核优先",
  auto_fallback: "顺位主备",
  multi_merge: "全源融合",
  beike: "贝壳找房",
  xingfuli: "幸福里",
  fang: "房天下",
  "917fc": "917房产网",
  "5i5j": "我爱我家",
  anjuke: "安居客",
  wuba: "58同城",
};

export const CHANNEL_LABELS = {
  sale: "二手房",
  rent: "整租",
  benchmark: "基准价",
  search: "检索",
  hot_districts: "区域热门",
};

export const EXCLUDED_LABELS = {
  duplicate_listing: "重复铺房已合并",
  room_mismatch: "室数不符",
  title_not_matched: "标题未命中",
  title_excluded: "标题已排除",
  foreclosure: "法拍房已剔除",
  shared_rent: "合租已剔除",
  area_below_range: "低于面积下限",
  area_above_range: "高于面积上限",
  invalid_price: "价格异常",
  invalid_rent: "租金异常",
  invalid_area: "面积缺失",
};

export const UPDATE_STATE_LABELS = {
  idle: "尚未检查",
  checking: "正在检查",
  up_to_date: "已是最新版",
  available: "发现新版本",
  unsupported: "需要手动更新",
  downloading: "正在下载",
  downloaded: "等待安装",
  installing: "正在安装",
  restarting: "即将重启",
  error: "更新失败",
};

const SCOPE_COLORS = {
  "全城": "var(--ink-secondary)",
  "高新区": "var(--accent)",
  "仓山区": "var(--river)",
  "鼓楼区": "#f59e0b",
  "台江区": "#ec4899",
  "晋安区": "#8b5cf6",
};

export function fmt(val, digits = 1, suffix = "") {
  if (val === null || val === undefined || val === "") return "—";
  const raw = Number(val);
  if (!Number.isFinite(raw)) return "—";
  const threshold = 0.5 * Math.pow(10, -digits);
  const num = Math.abs(raw) < threshold ? 0 : raw;
  return (
    num.toLocaleString("zh-CN", {
      minimumFractionDigits: digits,
      maximumFractionDigits: digits,
    }) + suffix
  );
}

export function median(nums) {
  const arr = (nums || [])
    .filter((v) => v !== null && v !== undefined && !Number.isNaN(Number(v)))
    .map(Number)
    .sort((a, b) => a - b);
  if (!arr.length) return null;
  const mid = Math.floor(arr.length / 2);
  return arr.length % 2 ? arr[mid] : (arr[mid - 1] + arr[mid]) / 2;
}

export function percentile(sortedNums, p) {
  if (!sortedNums || !sortedNums.length) return null;
  const idx = (sortedNums.length - 1) * p;
  const lo = Math.floor(idx);
  const hi = Math.ceil(idx);
  if (lo === hi) return sortedNums[lo];
  return sortedNums[lo] + (sortedNums[hi] - sortedNums[lo]) * (idx - lo);
}

export function escapeHtml(str) {
  return String(str ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

export function formatBytes(bytes) {
  const n = Number(bytes || 0);
  if (!Number.isFinite(n) || n <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let idx = 0;
  let val = n;
  while (val >= 1024 && idx < units.length - 1) {
    val /= 1024;
    idx += 1;
  }
  return `${val >= 10 || idx === 0 ? val.toFixed(0) : val.toFixed(1)} ${units[idx]}`;
}

export function parseKeywordList(raw) {
  return String(raw || "")
    .split(/[,，]/)
    .map((x) => x.trim())
    .filter(Boolean);
}

export function candidateSearchFields(c) {
  return {
    search_keyword: c.name,
    fang_newcode: c.fang_newcode || (c.source === "fang" && c.newcode) || "",
  };
}

export function canonicalSourceId(raw) {
  const s = String(raw || "").toLowerCase();
  if (s.startsWith("fang")) return "fang";
  if (s.startsWith("xingfuli")) return "xingfuli";
  if (s.startsWith("917fc")) return "917fc";
  if (s.startsWith("5i5j")) return "5i5j";
  if (s.startsWith("beike")) return "beike";
  if (s.startsWith("anjuke")) return "anjuke";
  if (s.startsWith("wuba")) return "wuba";
  if (s.startsWith("lianjia")) return "lianjia";
  return "other";
}

export function isSingleSourceStrategy(strategy) {
  return DEFAULT_SOURCE_PRIORITY.includes(strategy);
}

export function isCoreSource(id) {
  return id === "beike" || id === "xingfuli";
}

export function activeSourcesForStrategy(cfg) {
  const st = (cfg && cfg.strategy) || "xingfuli";
  if (isSingleSourceStrategy(st)) return [st];
  return Array.from(new Set((cfg && cfg.enabled_sources) || DEFAULT_SOURCE_PRIORITY));
}

export function renderSourceBadge(raw, opts = false) {
  const compact = typeof opts === "boolean" ? opts : Boolean(opts && opts.compact);
  const suffix = typeof opts === "object" && opts && opts.suffix != null ? String(opts.suffix) : "";
  const cid = canonicalSourceId(raw);
  const baseLabel = SOURCE_LABELS[raw] || SOURCE_LABELS[cid] || (raw && raw !== "other" ? raw : "未知");
  const label = suffix ? `${baseLabel} ${suffix}` : baseLabel;
  const xs = compact ? " source-badge-xs" : "";
  return `<span class="source-badge src-${escapeHtml(cid)}${xs}">${escapeHtml(label)}</span>`;
}

export function getSnapshotSources(snap) {
  const meta = (snap && snap.source_meta) || {};
  const sale = Array.from(
    new Set(((meta.sale_fetch && meta.sale_fetch.sources_used) || []).map(canonicalSourceId))
  );
  const rent = Array.from(
    new Set(((meta.rent_fetch && meta.rent_fetch.sources_used) || []).map(canonicalSourceId))
  );
  const all = Array.from(new Set([...sale, ...rent]));
  const tipParts = [];
  if (sale.length) tipParts.push(`售：${sale.map((id) => SOURCE_LABELS[id] || id).join("+")}`);
  if (rent.length) tipParts.push(`租：${rent.map((id) => SOURCE_LABELS[id] || id).join("+")}`);
  return { sale, rent, all, title: tipParts.join(" · ") };
}

export function snapshotSummary(snap) {
  if (!snap) {
    return { yieldLabel: "未采集", priceLine: "可在详情中采集", notice: "待采集数据后自动定位收益率区间" };
  }
  const meta = snap.source_meta || {};
  const saleMismatch = Number(meta.sale_excluded_counts?.community_mismatch || 0);
  const rentMismatch = Number(meta.rent_excluded_counts?.community_mismatch || 0);
  const mismatches = saleMismatch + rentMismatch;
  const mismatchNote = mismatches
    ? `小区名不匹配，已排除二手房 ${saleMismatch} 条、整租 ${rentMismatch} 条`
    : "";
  const hasSale = snap.sale_count_valid > 0 || snap.sale_unit_median != null;
  const hasRent = snap.rent_count_valid > 0 || snap.rent_unit_median != null;
  const hasRaw = mismatches > 0 || snap.sale_count_raw > 0 || snap.rent_count_raw > 0;
  const emptySearch = [meta.sale_fetch, meta.rent_fetch].some((channel) =>
    channel?.attempts?.some((a) => a.status === "empty")
  );
  const failed = snap.status === "failed" && !hasRaw && !emptySearch;

  let yieldLabel = fmt(snap.annual_yield_pct, 2, "%");
  let notice = "";
  if (snap.annual_yield_pct == null) {
    if (hasSale && hasRent) yieldLabel = "样本不足";
    else if (hasSale) yieldLabel = "缺整租样本";
    else if (hasRent) yieldLabel = "缺售房样本";
    else yieldLabel = failed ? "采集失败" : "无有效样本";
    notice = mismatchNote ? `${yieldLabel} · ${mismatchNote}` : `${yieldLabel}，暂无法计算租售比`;
  }

  let priceLine;
  if (hasSale || hasRent) {
    const sale = meta.yield_basis === "benchmark_fallback"
      ? `参考价 ${fmt(snap.fang_benchmark_price, 0)}`
      : `售 ${fmt(snap.sale_unit_median, 0)}`;
    priceLine = `${sale} / 租 ${fmt(snap.rent_unit_median, 1)}`;
  } else if (mismatches) {
    priceLine = `小区名不匹配，已排除 ${mismatches} 条`;
  } else {
    priceLine = failed ? "请查看数据源状态" : "有效房源 0 套";
  }
  return { yieldLabel, priceLine, notice, mismatchNote };
}

export function syncCompletionMessage(st) {
  if (st.last_error) return `采集出现异常：${st.last_error}`;
  const result = st.last_result;
  if (result?.preserved_existing) return result.warning || "本次未获有效样本，已保留当日数据";
  if (result?.snapshot) {
    const { notice } = snapshotSummary(result.snapshot);
    return `${result.display_name || "该小区"} · ${notice || "采集完成"}`;
  }
  if (result?.failed) return `采集结束，${result.failed} 个小区采集失败`;
  return "采集已结束";
}

export function renderSourceListBadges(ids, { compact = false, maxShow = 3, title = "" } = {}) {
  if (!ids || !ids.length) return "";
  const pills = ids.slice(0, maxShow).map((id) => renderSourceBadge(id, compact));
  if (ids.length > maxShow) {
    const xs = compact ? " source-badge-xs" : "";
    pills.push(`<span class="source-badge src-other${xs}">+${ids.length - maxShow}</span>`);
  }
  const titleAttr = title ? ` title="${escapeHtml(title)}"` : "";
  return `<span class="source-badge-group"${titleAttr}>${pills.join("")}</span>`;
}

export function renderSnapshotSourceBadges(snap, compact = false) {
  const info = getSnapshotSources(snap);
  return renderSourceListBadges(info.all, {
    compact,
    maxShow: compact ? 2 : 4,
    title: info.title,
  });
}

export function normalizeListingUrl(raw) {
  if (!raw) return "";
  const normalized = String(raw)
    .trim()
    .replace(
      /^https:\/\/m\.xflapp\.com\/([a-z0-9-]+)\/ershoufang\/([^/?#]+?)(?:\.html)?$/i,
      "https://m.xflapp.com/ershoufang/$1-$2.html"
    );
  return /^https?:\/\//i.test(normalized) ? normalized : "";
}

export function computeNetYieldPreview(saleUnit, rentUnit, disc, vac, hold, tx) {
  if (!saleUnit || saleUnit <= 0 || !rentUnit || rentUnit <= 0) return null;
  const d = Math.max(0, Math.min(50, Number(disc) || 0));
  const v = Math.max(0, Math.min(11.5, Number(vac) || 0));
  const h = Math.max(0, Number(hold) || 0);
  const t = Math.max(0, Math.min(50, Number(tx) || 0));
  const effSale = saleUnit * (1 - d / 100) * (1 + t / 100);
  const effRent = Math.max(0, rentUnit * (12 - v) - h);
  if (effSale <= 0) return null;
  const netYield = (effRent / effSale) * 100;
  const netPayback = netYield > 0 ? 100 / netYield : null;
  return { effSale, effRent, netYield, netPayback };
}

export function computeLeveragePreview(
  saleUnit,
  rentUnit,
  areaSqm,
  { disc = 5, vac = 0.5, hold = 12, tx = 3 } = {},
  { downPaymentPct = 20, mortgageRatePct = 3.05, loanYears = 30, targetNetYieldPct = 3.5 } = {}
) {
  if (!Number.isFinite(saleUnit) || saleUnit <= 0 || !Number.isFinite(rentUnit) || rentUnit <= 0) return null;
  const numOr = (val, fb) => {
    if (val === null || val === undefined || val === "") return fb;
    const n = Number(val);
    return Number.isFinite(n) ? n : fb;
  };
  const area = Math.max(10, Math.min(1000, numOr(areaSqm, 85)));
  const d = Math.max(0, Math.min(50, numOr(disc, 0)));
  const v = Math.max(0, Math.min(11.5, numOr(vac, 0)));
  const h = Math.max(0, numOr(hold, 0));
  const t = Math.max(0, Math.min(50, numOr(tx, 0)));
  const dp = Math.max(10, Math.min(100, numOr(downPaymentPct, 20)));
  const rate = Math.max(0, Math.min(20, numOr(mortgageRatePct, 0)));
  const years = Math.max(1, Math.min(40, Math.round(numOr(loanYears, 30))));
  const targetY = Math.max(0.5, Math.min(20, numOr(targetNetYieldPct, 3.5)));

  const dealUnit = saleUnit * (1 - d / 100);
  const effRentAnnual = Math.max(0, rentUnit * (12 - v) - h);
  const dealTotal = dealUnit * area;
  const txYuan = dealTotal * (t / 100);
  const effTotalWan = (dealTotal + txYuan) / 10000;
  const loanYuan = dealTotal * (1 - dp / 100);
  const cashInvestedYuan = dealTotal * (dp / 100) + txYuan;

  const months = years * 12;
  const r = rate / 100 / 12;
  const pmtFactor = r <= 1e-9 ? 1 / months : (r * Math.pow(1 + r, months)) / (Math.pow(1 + r, months) - 1);
  const monthlyMortgage = loanYuan * pmtFactor;
  const monthlyNetRent = (effRentAnnual * area) / 12;
  const monthlyNetCashflow = monthlyNetRent - monthlyMortgage;
  const dscr = monthlyMortgage > 0 ? monthlyNetRent / monthlyMortgage : null;
  const cashOnCashPct = cashInvestedYuan > 0 ? ((monthlyNetCashflow * 12) / cashInvestedYuan) * 100 : null;

  const factorEff = (1 - d / 100) * (1 + t / 100);
  const targetBuyUnit = effRentAnnual > 0 && factorEff > 0 ? effRentAnnual / (targetY / 100) / factorEff : null;
  const targetBuyTotalWan = targetBuyUnit != null ? (targetBuyUnit * area) / 10000 : null;
  const gapToTargetPct = targetBuyUnit != null ? ((saleUnit - targetBuyUnit) / saleUnit) * 100 : null;

  const loanRatio = (1 - d / 100) * (1 - dp / 100);
  const breakevenUnit =
    effRentAnnual > 0 && loanRatio > 1e-6 && pmtFactor > 0
      ? effRentAnnual / 12 / (loanRatio * pmtFactor)
      : null;
  const breakevenTotalWan = breakevenUnit != null ? (breakevenUnit * area) / 10000 : null;

  return {
    area,
    effTotalWan,
    cashInvestedWan: cashInvestedYuan / 10000,
    loanAmountWan: loanYuan / 10000,
    monthlyMortgage,
    monthlyNetRent,
    monthlyNetCashflow,
    dscr,
    cashOnCashPct,
    targetBuyUnit,
    targetBuyTotalWan,
    gapToTargetPct,
    breakevenUnit,
    breakevenTotalWan,
  };
}

export function listingTrackingKey(rec) {
  if (!rec) return "";
  return `${rec.listing_type || ""}:${canonicalSourceId(rec.source)}:${rec.source_listing_id || ""}`;
}

export function assetGradeClass(grade) {
  if (grade === "A") return "grade-a";
  if (grade === "B") return "grade-b";
  if (grade === "C") return "grade-c";
  return "grade-d";
}

export function sortItems(items, mode) {
  const arr = (items || []).slice();
  const num = (v, fb) => (v === null || v === undefined ? fb : Number(v));
  if (mode === "score_desc") {
    arr.sort(
      (a, b) =>
        num(b.insights_summary && b.insights_summary.total_score, -1) -
        num(a.insights_summary && a.insights_summary.total_score, -1)
    );
  } else if (mode === "gross_desc") {
    arr.sort((a, b) => num(b.latest && b.latest.annual_yield_pct, -1) - num(a.latest && a.latest.annual_yield_pct, -1));
  } else if (mode === "net_desc") {
    arr.sort((a, b) => num(b.latest && b.latest.net_annual_yield_pct, -1) - num(a.latest && a.latest.net_annual_yield_pct, -1));
  } else if (mode === "sale_asc") {
    arr.sort((a, b) => num(a.latest && a.latest.sale_unit_median, 1e9) - num(b.latest && b.latest.sale_unit_median, 1e9));
  } else if (mode === "sale_desc") {
    arr.sort((a, b) => num(b.latest && b.latest.sale_unit_median, -1) - num(a.latest && a.latest.sale_unit_median, -1));
  } else if (mode === "rent_desc") {
    arr.sort((a, b) => num(b.latest && b.latest.rent_unit_median, -1) - num(a.latest && a.latest.rent_unit_median, -1));
  } else if (mode === "samples_desc") {
    const cnt = (x) => ((x.latest && x.latest.sale_count_valid) || 0) + ((x.latest && x.latest.rent_count_valid) || 0);
    arr.sort((a, b) => cnt(b) - cnt(a));
  }
  return arr;
}

export function scopeColor(name, idx = 0) {
  if (SCOPE_COLORS[name]) return SCOPE_COLORS[name];
  const fallback = ["var(--accent)", "var(--river)", "#f59e0b", "#ec4899", "#8b5cf6", "#14b8a6"];
  return fallback[idx % fallback.length];
}

export function beikeVerificationPage(source) {
  const t = source?.telemetry;
  if (source?.id !== "beike" || !["circuit_open", "half_open"].includes(t?.state)) return "";
  return beikeListingPage(t.verification_page);
}

export function beikeListingPage(page) {
  if (typeof page !== "string") return "";
  try {
    const url = new URL(page);
    if (url.protocol !== "https:" || url.port || url.href !== url.origin + url.pathname) return "";
    const saleOrCommunity =
      /^[a-z0-9-]+\.ke\.com$/.test(url.hostname) && /^\/(ershoufang|xiaoqu)\//.test(url.pathname);
    const rent = /^[a-z0-9-]+\.zu\.ke\.com$/.test(url.hostname) && url.pathname.startsWith("/zufang/");
    return saleOrCommunity || rent ? url.href : "";
  } catch {
    return "";
  }
}

export function beikeVerificationAction(page, includeAppCheck = false) {
  if (!page) return "";
  const button = includeAppCheck
    ? '<button type="button" class="btn btn-glass btn-xs" data-beike-access="last_blocked">用应用验证此页</button>'
    : "";
  return `<div class="beike-verification"><a class="btn btn-ghost btn-xs" data-external-link href="${escapeHtml(page)}" target="_blank" rel="noopener noreferrer">打开贝壳原页验证 ↗</a>${button ? ` ${button}` : ""}<span>按网页提示完成验证，等提示时间到了再回这里测试。</span></div>`;
}

export function beikeCheckMessage(res) {
  const session = { guest: "应用使用访客身份", configured: "应用已保存登录信息" }[res.session_mode];
  const skipped = res.attempted === false;
  const message = res.message || "";
  let outcome;
  switch (res.status) {
    case "ok":
    case "empty":
      if (res.attempted !== true || !res.ok) {
        outcome = "还没有确认能否读取房源。";
      } else if (res.status === "empty") {
        outcome = "已打开房源列表，符合条件的有 0 套。";
      } else {
        outcome = Number.isInteger(res.fetched_count) && res.fetched_count > 0
          ? `已读到 ${res.fetched_count} 套房源。` : "已打开房源列表。";
      }
      break;
    case "needs_cookie": {
      const action = res.session_mode === "configured" ? "请更新应用的登录信息后再试。" : "可以先在浏览器里看房。";
      outcome = `${skipped ? "上次查询时，" : ""}贝壳要求登录。${action}`;
      break;
    }
    case "needs_verification":
    case "blocked":
    case "cooldown": {
      const seconds = res.source_status?.telemetry?.by_source?.beike?.cooldown_remaining_secs;
      const minutes = seconds > 0 ? Math.ceil(seconds / 60) : message.match(/剩余\s*约?\s*(\d+)\s*分钟/)?.[1];
      if (res.status === "needs_verification" || message.includes("人工安全验证")) {
        outcome = "贝壳要求验证，请打开房源页，按网页提示操作。";
      } else if (message.includes("正在进行")) outcome = "已有测试正在进行，请稍等。";
      else if (message.includes("请先核验")) outcome = "请先测试上次受限的房源页。";
      else outcome = "贝壳暂时限制了访问。";
      if (minutes) outcome += `约 ${minutes} 分钟后再试。`;
      break;
    }
    case "busy":
      outcome = "已有测试正在进行，请稍等。";
      break;
    case "no_target":
      outcome = "没有待验证的房源页，可以先测试二手房或整租。";
      break;
    case "invalid_target":
      outcome = message.includes("请先核验") ? "请先测试上次受限的房源页。"
        : res.page_url ? "这个页面请在贝壳官网查看。" : "请确认城市和小区后再试。";
      break;
    case "unsupported_city":
      outcome = "暂时查不到这个城市，请检查城市名或换一个城市。";
      break;
    default:
      outcome = "这次没能读取房源，暂时无法确认房源数量。";
  }
  return [skipped && "这次未查询。", outcome, session && `（${session}）`].filter(Boolean).join("");
}

export function isUpdateAvailableState(st) {
  if (!st) return false;
  const hasNew = Boolean(st.latest_version && st.latest_version !== st.current_version);
  return (
    ["available", "unsupported", "downloading", "downloaded", "installing", "restarting"].includes(st.state) ||
    (st.state === "error" && hasNew)
  );
}

export function buildDailyMacroSeries(items) {
  const byDate = new Map();
  for (const it of items || []) {
    const pts = it.history_points || [];
    for (const hp of pts) {
      if (!hp.date) continue;
      if (!byDate.has(hp.date)) {
        byDate.set(hp.date, { gross: [], net: [], sale: [], rent: [] });
      }
      const bucket = byDate.get(hp.date);
      if (hp.annual_yield_pct != null) bucket.gross.push(Number(hp.annual_yield_pct));
      if (hp.net_annual_yield_pct != null) bucket.net.push(Number(hp.net_annual_yield_pct));
      if (hp.sale_unit_median != null && hp.sale_unit_median > 0) bucket.sale.push(Number(hp.sale_unit_median));
      if (hp.rent_unit_median != null && hp.rent_unit_median > 0) bucket.rent.push(Number(hp.rent_unit_median));
    }
  }
  const dates = Array.from(byDate.keys()).sort();
  return dates.map((d) => {
    const b = byDate.get(d);
    return {
      date: d,
      gross: median(b.gross),
      net: median(b.net),
      sale: median(b.sale),
      rent: median(b.rent),
      count: b.gross.length,
    };
  });
}
