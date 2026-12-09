import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

import {
  DEFAULT_SOURCE_PRIORITY,
  activeSourcesForStrategy,
  assetGradeClass,
  beikeCheckMessage,
  beikeVerificationAction,
  beikeVerificationPage,
  computeLeveragePreview,
  computeNetYieldPreview,
  fmt,
  getSnapshotSources,
  isCoreSource,
  isSingleSourceStrategy,
  listingTrackingKey,
  median,
  normalizeListingUrl,
  parseKeywordList,
  percentile,
  renderSourceBadge,
  sortItems,
} from "../../frontend/js/format.js";
import { tauriDispatch } from "../../frontend/js/api.js";

test("normalizeListingUrl converts legacy Xingfuli URLs and preserves canonical or foreign URLs", () => {
  assert.equal(
    normalizeListingUrl("https://m.xflapp.com/fz/ershoufang/123456"),
    "https://m.xflapp.com/ershoufang/fz-123456.html"
  );
  assert.equal(
    normalizeListingUrl("https://m.xflapp.com/bj/ershoufang/abc_99.html"),
    "https://m.xflapp.com/ershoufang/bj-abc_99.html"
  );
  assert.equal(
    normalizeListingUrl("https://m.xflapp.com/ershoufang/fz-123456.html"),
    "https://m.xflapp.com/ershoufang/fz-123456.html"
  );
  assert.equal(
    normalizeListingUrl("https://fz.ke.com/ershoufang/10510001.html"),
    "https://fz.ke.com/ershoufang/10510001.html"
  );
  assert.equal(normalizeListingUrl(""), "");
  assert.equal(normalizeListingUrl(null), "");
  assert.equal(normalizeListingUrl("javascript:alert(1)"), "");
  assert.equal(normalizeListingUrl("data:text/html,<script>alert(1)</script>"), "");
  assert.equal(fmt(-0.001, 0, " 元/月"), "0 元/月");
  assert.equal(fmt(Number.POSITIVE_INFINITY, 1), "—");
});

test("activeSourcesForStrategy handles single-source, multi-source, and default configs", () => {
  assert.deepEqual(activeSourcesForStrategy(null), ["xingfuli"]);
  assert.deepEqual(
    activeSourcesForStrategy({ strategy: "xingfuli", enabled_sources: ["beike", "xingfuli", "917fc"] }),
    ["xingfuli"]
  );
  assert.deepEqual(
    activeSourcesForStrategy({ strategy: "beike", enabled_sources: ["xingfuli"] }),
    ["beike"]
  );
  assert.deepEqual(
    activeSourcesForStrategy({ strategy: "core_first", enabled_sources: ["beike", "xingfuli", "beike"] }),
    ["beike", "xingfuli"]
  );
  assert.deepEqual(
    activeSourcesForStrategy({ strategy: "multi_merge" }),
    DEFAULT_SOURCE_PRIORITY
  );

  assert.equal(isSingleSourceStrategy("xingfuli"), true);
  assert.equal(isSingleSourceStrategy("917fc"), true);
  assert.equal(isSingleSourceStrategy("core_first"), false);
  assert.equal(isSingleSourceStrategy("auto_fallback"), false);
  assert.equal(isCoreSource("beike"), true);
  assert.equal(isCoreSource("xingfuli"), true);
  assert.equal(isCoreSource("fang"), false);
});

test("beikeVerificationPage allows strict Beike HTTPS paths only during circuit_open or half_open", () => {
  const validSale = {
    id: "beike",
    telemetry: { state: "circuit_open", verification_page: "https://fz.ke.com/ershoufang/rs中海/" },
  };
  assert.equal(beikeVerificationPage(validSale), "https://fz.ke.com/ershoufang/rs%E4%B8%AD%E6%B5%B7/");

  const validCommunity = {
    id: "beike",
    telemetry: { state: "half_open", verification_page: "https://bj.ke.com/xiaoqu/1111027382209/" },
  };
  assert.equal(beikeVerificationPage(validCommunity), "https://bj.ke.com/xiaoqu/1111027382209/");

  const validRent = {
    id: "beike",
    telemetry: { state: "circuit_open", verification_page: "https://fz.zu.ke.com/zufang/rs123/" },
  };
  assert.equal(beikeVerificationPage(validRent), "https://fz.zu.ke.com/zufang/rs123/");

  assert.equal(
    beikeVerificationPage({
      id: "beike",
      telemetry: { state: "healthy", verification_page: "https://fz.ke.com/ershoufang/" },
    }),
    ""
  );
  assert.equal(
    beikeVerificationPage({
      id: "xingfuli",
      telemetry: { state: "circuit_open", verification_page: "https://fz.ke.com/ershoufang/" },
    }),
    ""
  );
  assert.equal(
    beikeVerificationPage({
      id: "beike",
      telemetry: { state: "circuit_open", verification_page: "http://fz.ke.com/ershoufang/" },
    }),
    ""
  );
  assert.equal(
    beikeVerificationPage({
      id: "beike",
      telemetry: { state: "circuit_open", verification_page: "https://fz.ke.com/ershoufang/?foo=1" },
    }),
    ""
  );
  assert.equal(
    beikeVerificationPage({
      id: "beike",
      telemetry: { state: "circuit_open", verification_page: "https://fz.ke.com/ershoufang/#top" },
    }),
    ""
  );
  assert.equal(
    beikeVerificationPage({
      id: "beike",
      telemetry: { state: "circuit_open", verification_page: "https://fz.ke.com:8443/ershoufang/" },
    }),
    ""
  );
  assert.equal(
    beikeVerificationPage({
      id: "beike",
      telemetry: { state: "circuit_open", verification_page: "https://ke.com.evil.example/ershoufang/" },
    }),
    ""
  );
  assert.equal(
    beikeVerificationPage({
      id: "beike",
      telemetry: { state: "circuit_open", verification_page: "https://fz.ke.com/login/" },
    }),
    ""
  );
});

test("beikeVerificationAction uses data-external-link without listing-link conflict", () => {
  assert.equal(beikeVerificationAction(""), "");
  const html = beikeVerificationAction("https://fz.ke.com/ershoufang/", true);
  assert.match(html, /class="beike-verification"/);
  assert.match(html, /data-external-link/);
  assert.doesNotMatch(html, /listing-link/);
  assert.match(html, /data-beike-access="last_blocked"/);
});

test("Beike listing tests are available before expanding the login settings", () => {
  const html = readFileSync(new URL("../../frontend/index.html", import.meta.url), "utf8");
  const details = html.match(/(<details\b[^>]*\bid="cookieLoginDetails"[^>]*>)([\s\S]*?)<\/details>/i);
  assert.ok(details, "the login settings should use a native disclosure");
  assert.doesNotMatch(details[1], /\sopen(?:\s*=|[\s>])/i);
  assert.match(details[2], /<summary\b/);
  assert.match(details[2], /<textarea\b[^>]*\bid="cookieInput"/);
  for (const id of ["btnTestCookie", "btnBeikeAccess"]) {
    const button = new RegExp('<button\\b[^>]*\\bid="' + id + '"');
    assert.match(html, button);
    assert.doesNotMatch(details[2], button);
  }
});

test("Beike results tell a first-time user which login failed and whether a check ran", () => {
  const login = { status: "needs_cookie", ok: false, message: "AuthRequired: fixture" };
  const guest = beikeCheckMessage({ ...login, attempted: true, session_mode: "guest" });
  assert.match(guest, /访客/);
  assert.match(guest, /贝壳要求登录/);
  assert.doesNotMatch(guest, /上次|AuthRequired|Cookie/i);

  const saved = beikeCheckMessage({ ...login, attempted: false, session_mode: "configured" });
  assert.match(saved, /已保存登录信息/);
  assert.match(saved, /上次/);
  assert.match(saved, /未查询/);
  assert.match(saved, /更新.*登录信息/);
  assert.doesNotMatch(saved, /AuthRequired|Cookie/i);
});

test("Beike results report returned listings and distinguish an empty list from a failed request", () => {
  const result = { attempted: true, ok: true, session_mode: "guest", message: "fixture" };
  const listings = beikeCheckMessage({ ...result, status: "ok", fetched_count: 4 });
  assert.match(listings, /4\s*套/);
  const empty = beikeCheckMessage({ ...result, status: "empty", fetched_count: 0 });
  assert.match(empty, /0\s*套/);
  const error = beikeCheckMessage({ ...result, status: "error", ok: false, fetched_count: 0 });
  assert.doesNotMatch(error, /0\s*套/);
});

test("Beike verification and cooldown results explain the next action without exposing server diagnostics", () => {
  const cooldown = beikeCheckMessage({
    status: "cooldown", attempted: false, ok: false, message: "SourceBlocked: fixture",
    source_status: { telemetry: { by_source: { beike: { cooldown_remaining_secs: 61 } } } },
  });
  assert.match(cooldown, /2\s*分钟/);
  assert.match(cooldown, /未查询/);
  assert.doesNotMatch(cooldown, /SourceBlocked/);
  const challenge = beikeCheckMessage({ status: "needs_verification", attempted: true, ok: false });
  assert.match(challenge, /打开房源页/);
  assert.doesNotMatch(challenge, /未查询|要求登录/);
});

test("getSnapshotSources deduplicates canonical sources and formats tooltips", () => {
  const info = getSnapshotSources({
    source_meta: {
      sale_fetch: { sources_used: ["xingfuli_esf", "beike_esf", "xingfuli"] },
      rent_fetch: { sources_used: ["beike_zu", "917fc_zu"] },
    },
  });
  assert.deepEqual(info.sale, ["xingfuli", "beike"]);
  assert.deepEqual(info.rent, ["beike", "917fc"]);
  assert.deepEqual(info.all, ["xingfuli", "beike", "917fc"]);
  assert.equal(info.title, "售：幸福里+贝壳找房 · 租：贝壳找房+917房产网");

  assert.deepEqual(getSnapshotSources(null), { sale: [], rent: [], all: [], title: "" });
});

test("renderSourceBadge supports neutral fallback, compact mode, and count suffix", () => {
  assert.equal(
    renderSourceBadge("", false),
    '<span class="source-badge src-other">未知</span>'
  );
  assert.equal(
    renderSourceBadge("other", true),
    '<span class="source-badge src-other source-badge-xs">未知</span>'
  );
  assert.equal(
    renderSourceBadge("xingfuli", { compact: true, suffix: 12 }),
    '<span class="source-badge src-xingfuli source-badge-xs">幸福里 12</span>'
  );
});

test("computeNetYieldPreview computes net yield, payback, and clamps invalid ranges", () => {
  const res = computeNetYieldPreview(20000, 50, 5, 0.5, 12, 3);
  assert.ok(res);
  assert.ok(Math.abs(res.effSale - 19570) < 1e-9);
  assert.ok(Math.abs(res.effRent - 563) < 1e-9);
  assert.ok(Math.abs(res.netYield - (563 / 19570) * 100) < 1e-9);
  assert.ok(Math.abs(res.netPayback - 100 / res.netYield) < 1e-9);

  assert.equal(computeNetYieldPreview(0, 50, 5, 0.5, 12, 3), null);
  assert.equal(computeNetYieldPreview(20000, 0, 5, 0.5, 12, 3), null);

  const zeroRent = computeNetYieldPreview(20000, 10, 0, 0, 500, 0);
  assert.equal(zeroRent.effRent, 0);
  assert.equal(zeroRent.netYield, 0);
  assert.equal(zeroRent.netPayback, null);

  const clamped = computeNetYieldPreview(10000, 100, 99, 20, -10, 99);
  assert.ok(Math.abs(clamped.effSale - 10000 * 0.5 * 1.5) < 1e-9);
  assert.ok(Math.abs(clamped.effRent - 100 * 0.5) < 1e-9);
});

test("parseKeywordList splits ASCII and Chinese commas and strips empty tokens", () => {
  assert.deepEqual(parseKeywordList("复式, LOFT，跃层 , ,  平层 "), ["复式", "LOFT", "跃层", "平层"]);
  assert.deepEqual(parseKeywordList(""), []);
  assert.deepEqual(parseKeywordList(null), []);
});

test("sortItems orders by requested metric without mutating input array", () => {
  const items = [
    { id: 1, latest: { annual_yield_pct: 2.1, net_annual_yield_pct: 1.6, sale_unit_median: 25000, rent_unit_median: 40, sale_count_valid: 4, rent_count_valid: 3 } },
    { id: 2, latest: null },
    { id: 3, latest: { annual_yield_pct: 4.5, net_annual_yield_pct: 3.8, sale_unit_median: 12000, rent_unit_median: 55, sale_count_valid: 10, rent_count_valid: 8 } },
    { id: 4, latest: { annual_yield_pct: 3.2, net_annual_yield_pct: 2.7, sale_unit_median: 18000, rent_unit_median: 48, sale_count_valid: 2, rent_count_valid: 1 } },
  ];
  const originalOrder = items.map((x) => x.id);

  assert.deepEqual(sortItems(items, "gross_desc").map((x) => x.id), [3, 4, 1, 2]);
  assert.deepEqual(sortItems(items, "net_desc").map((x) => x.id), [3, 4, 1, 2]);
  assert.deepEqual(sortItems(items, "sale_asc").map((x) => x.id), [3, 4, 1, 2]);
  assert.deepEqual(sortItems(items, "sale_desc").map((x) => x.id), [1, 4, 3, 2]);
  assert.deepEqual(sortItems(items, "rent_desc").map((x) => x.id), [3, 4, 1, 2]);
  assert.deepEqual(sortItems(items, "samples_desc").map((x) => x.id), [3, 1, 4, 2]);
  assert.deepEqual(items.map((x) => x.id), originalOrder);
});

test("median and percentile compute accurate statistics and handle empty inputs", () => {
  assert.equal(median([]), null);
  assert.equal(median([null, undefined, Number.NaN]), null);
  assert.equal(median([9, 1, 5]), 5);
  assert.equal(median([10, 2, 4, 8]), 6);
  assert.equal(median(["3", null, 7, 5]), 5);

  assert.equal(percentile([], 0.5), null);
  assert.equal(percentile([10, 20, 30, 40, 50], 0), 10);
  assert.equal(percentile([10, 20, 30, 40, 50], 0.25), 20);
  assert.equal(percentile([10, 20, 30, 40, 50], 0.5), 30);
  assert.equal(percentile([10, 20, 30, 40, 50], 0.75), 40);
  assert.equal(percentile([10, 20, 30, 40, 50], 1), 50);
  assert.equal(percentile([10, 20], 0.25), 12.5);
});

test("tauriDispatch maps REST routes to exact Tauri commands and camelCase payloads", async () => {
  const calls = [];
  const mockInvoke = async (cmd, args) => {
    calls.push({ cmd, args });
    return { ok: true, cmd, args };
  };

  await tauriDispatch("/api/overview?days=14", {}, mockInvoke);
  await tauriDispatch("/api/overview", {}, mockInvoke);
  await tauriDispatch("/api/sources", {}, mockInvoke);
  await tauriDispatch(
    "/api/sources/beike/verify",
    { method: "POST", body: JSON.stringify({ target: "rent", city: "福州", keyword: "中海寰宇" }) },
    mockInvoke
  );
  await tauriDispatch(
    "/api/sources/beike/verify",
    { method: "POST", body: JSON.stringify({ target: "last_blocked" }) },
    mockInvoke
  );
  await tauriDispatch("/api/communities/42/history?days=60", {}, mockInvoke);
  await tauriDispatch(
    "/api/communities/42/listings?date=2026-04-01&type=sale&include_excluded=1",
    {},
    mockInvoke
  );
  await tauriDispatch("/api/communities/42/listings?include_excluded=0", {}, mockInvoke);
  await tauriDispatch("/api/export?format=json&community_id=42&days=180", {}, mockInvoke);
  await tauriDispatch("/api/export", {}, mockInvoke);
  await tauriDispatch(
    "/api/communities/7",
    { method: "PATCH", body: JSON.stringify({ enabled: false }) },
    mockInvoke
  );
  await tauriDispatch("/api/communities/7", { method: "DELETE" }, mockInvoke);
  await tauriDispatch("/api/insights", {}, mockInvoke);
  await tauriDispatch("/api/communities/42/insights", {}, mockInvoke);
  await tauriDispatch("/api/alerts/config", {}, mockInvoke);
  await tauriDispatch(
    "/api/alerts/config",
    { method: "POST", body: JSON.stringify({ min_net_yield_pct: 3.8, desktop_notify: false }) },
    mockInvoke
  );
  await tauriDispatch("/api/alerts/test", { method: "POST", body: "{}" }, mockInvoke);
  await tauriDispatch("/api/desktop/behavior", {}, mockInvoke);
  await tauriDispatch(
    "/api/desktop/behavior",
    { method: "POST", body: JSON.stringify({ close_to_tray: true }) },
    mockInvoke
  );

  assert.deepEqual(calls, [
    { cmd: "get_overview", args: { days: 14 } },
    { cmd: "get_overview", args: { days: 30 } },
    { cmd: "get_source_config", args: undefined },
    { cmd: "verify_beike_access", args: { target: "rent", city: "福州", keyword: "中海寰宇" } },
    { cmd: "verify_beike_access", args: { target: "last_blocked", city: null, keyword: null } },
    { cmd: "get_community_history", args: { communityId: 42, days: 60 } },
    {
      cmd: "get_community_listings",
      args: { communityId: 42, date: "2026-04-01", listingType: "sale", includeExcluded: true },
    },
    {
      cmd: "get_community_listings",
      args: { communityId: 42, date: null, listingType: null, includeExcluded: false },
    },
    { cmd: "export_data", args: { format: "json", communityId: 42, days: 180 } },
    { cmd: "export_data", args: { format: "csv", communityId: null, days: 365 } },
    { cmd: "update_community", args: { communityId: 7, fields: { enabled: false } } },
    { cmd: "delete_community", args: { communityId: 7 } },
    { cmd: "get_market_insights", args: undefined },
    { cmd: "get_community_insights", args: { communityId: 42 } },
    { cmd: "get_alert_config", args: undefined },
    { cmd: "update_alert_config", args: { payload: { min_net_yield_pct: 3.8, desktop_notify: false } } },
    { cmd: "test_alert_delivery", args: undefined },
    { cmd: "get_desktop_behavior", args: undefined },
    { cmd: "update_desktop_behavior", args: { payload: { close_to_tray: true } } },
  ]);

  await assert.rejects(() => tauriDispatch("/api/does-not-exist", {}, mockInvoke), /未匹配的原生指令路由/);
  await assert.rejects(() => tauriDispatch("/api/overview", {}, null), /不可用/);
});

test("computeLeveragePreview computes DSCR, CoC, target buy price, and DSCR breakeven consistently", () => {
  const res = computeLeveragePreview(
    12000,
    38,
    90,
    { disc: 5, vac: 0.5, hold: 12, tx: 3 },
    { downPaymentPct: 20, mortgageRatePct: 3.05, loanYears: 30, targetNetYieldPct: 3.5 }
  );
  assert.ok(res);
  assert.ok(res.monthlyMortgage > 3000);
  assert.ok(res.monthlyNetRent > 2800);
  assert.ok(res.dscr > 0.7 && res.dscr < 1.2);
  const netCheck = computeNetYieldPreview(res.targetBuyUnit, 38, 5, 0.5, 12, 3);
  assert.ok(Math.abs(netCheck.netYield - 3.5) < 1e-6);

  const dscrCheck = computeLeveragePreview(
    res.breakevenUnit,
    38,
    90,
    { disc: 5, vac: 0.5, hold: 12, tx: 3 },
    { downPaymentPct: 20, mortgageRatePct: 3.05, loanYears: 30, targetNetYieldPct: 3.5 }
  );
  assert.ok(Math.abs(dscrCheck.dscr - 1.0) < 1e-6);
  assert.equal(computeLeveragePreview(0, 38, 90), null);
  assert.equal(computeLeveragePreview(Number.POSITIVE_INFINITY, 38, 90), null);
  const clampedMin = computeLeveragePreview(
    12000,
    38,
    0,
    { disc: 5, vac: 0.5, hold: 12, tx: 3 },
    { downPaymentPct: 0, mortgageRatePct: 0, loanYears: 0, targetNetYieldPct: 0 }
  );
  assert.equal(clampedMin.area, 10);
});

test("listingTrackingKey, assetGradeClass, and score_desc sorting handle insights fields", () => {
  assert.equal(
    listingTrackingKey({ listing_type: "sale", source: "xingfuli_esf", source_listing_id: "xfl_s_99" }),
    "sale:xingfuli:xfl_s_99"
  );
  assert.equal(assetGradeClass("A"), "grade-a");
  assert.equal(assetGradeClass("B"), "grade-b");
  assert.equal(assetGradeClass("C"), "grade-c");
  assert.equal(assetGradeClass("D"), "grade-d");

  const scored = [
    { id: 1, insights_summary: { total_score: 61.5 } },
    { id: 2, insights_summary: null },
    { id: 3, insights_summary: { total_score: 84.2 } },
  ];
  assert.deepEqual(sortItems(scored, "score_desc").map((x) => x.id), [3, 1, 2]);
});
