import {
  DEFAULT_SOURCE_PRIORITY,
  SOURCE_LABELS,
  STRATEGY_LABELS,
  CHANNEL_LABELS,
  fmt,
  escapeHtml,
  isSingleSourceStrategy,
  isCoreSource,
  activeSourcesForStrategy,
  renderSourceBadge,
  beikeListingPage,
  beikeVerificationPage,
  beikeVerificationAction,
  beikeCheckMessage,
} from "./format.js";
import { api, openExternalUrl } from "./api.js";
import { state, getSelectedItem, $, showToast, openModal } from "./ui.js";

let sourceDraft = null;
let sourceCatalog = [];
let sourceAlerts = [];
let beikeAccessCheck = null;
let cookieTestSource = "";
let hooks = {
  onOverviewRefresh: null,
  loadCityDatalist: null,
};

function getSelectedCookieSource() {
  return (($("cookieSourceSelect") && $("cookieSourceSelect").value) || "beike").trim();
}

function clearCookieTestResult() {
  const resEl = $("cookieTestResult");
  if (!resEl) return;
  resEl.className = "cookie-result hidden";
  resEl.textContent = "";
  delete resEl.dataset.testSource;
}

function clearEditorBeikeCheck() {
  if (beikeAccessCheck?.origin === "editor") {
    beikeAccessCheck.origin = null;
  }
}

function applySourceStatusUpdate(st) {
  if (!st) return;
  if (state.overview) {
    state.overview.source_status = st;
  }
  updateTopbarSourcePill(st.config, st.sources, st.telemetry);
}

export function updateTopbarSourcePill(cfg, sources, telemetry) {
  const srcDot = $("sourceDot");
  const srcTxt = $("sourcePillText");
  const btnSrc = $("btnOpenSources");
  if (!cfg || !srcDot || !srcTxt) return;

  const st = cfg.strategy || "xingfuli";
  const singleSource = isSingleSourceStrategy(st);
  const activeSources = activeSourcesForStrategy(cfg);
  const bySrc = (telemetry && telemetry.by_source) || {};
  const openIds = [];
  const degradedIds = [];
  const loginRequiredIds = [];
  let readyCount = 0;
  let beikeReady = false;
  for (const sid of activeSources) {
    const te = bySrc[sid];
    const sObj = (sources || []).find((x) => x.id === sid);
    const h = (te && te.state) || (sObj && sObj.health) || "healthy";
    if (h === "circuit_open") openIds.push(sid);
    else if (h === "degraded" || h === "half_open") degradedIds.push(sid);
    else if (h === "needs_cookie") {
      if (sid === "beike" || st === sid || (sObj && sObj.cookie_configured)) {
        loginRequiredIds.push(sid);
      }
    } else {
      readyCount += 1;
      if (sid === "beike") beikeReady = true;
    }
  }

  srcDot.classList.remove("on", "warn");
  srcDot.classList.add(openIds.length > 0 || degradedIds.length > 0 || loginRequiredIds.length > 0 ? "warn" : "on");
  const label = STRATEGY_LABELS[st] || st;
  if (openIds.length > 0) {
    srcTxt.textContent = singleSource ? `${label}·熔断` : `${label}·${openIds.length}源熔断`;
  } else if (loginRequiredIds.length > 0) {
    if (singleSource) {
      srcTxt.textContent = `${label}·需登录`;
    } else if (loginRequiredIds.length === 1) {
      const who = SOURCE_LABELS[loginRequiredIds[0]] || loginRequiredIds[0];
      srcTxt.textContent = `${label}·${who}需登录`;
    } else {
      srcTxt.textContent = `${label}·${loginRequiredIds.length}源需登录`;
    }
  } else if (degradedIds.length > 0) {
    srcTxt.textContent = `${label}·降级`;
  } else if (st === "core_first") {
    srcTxt.textContent = beikeReady ? "贝壳+幸福里" : "双核·幸福里为主";
  } else {
    srcTxt.textContent =
      st === "auto_fallback" || st === "multi_merge" ? `${label}·${readyCount}源就绪` : `源:${label}`;
  }
  if (btnSrc) {
    const scopeDesc = singleSource
      ? `仅使用 ${label}`
      : `优先级：${(cfg.priority || []).map((id) => SOURCE_LABELS[id] || id).join(" → ")}`;
    const alertPart =
      openIds.length > 0
        ? ` | ⚠️ 已熔断：${openIds.map((id) => SOURCE_LABELS[id] || id).join("、")}`
        : loginRequiredIds.length > 0
          ? ` | ⚠️ 需要登录：${loginRequiredIds.map((id) => SOURCE_LABELS[id] || id).join("、")}`
          : degradedIds.length > 0
            ? ` | ⚠️ 降级/试探：${degradedIds.map((id) => SOURCE_LABELS[id] || id).join("、")}`
            : " | 就绪数据源运行正常";
    btnSrc.title = `策略：${label} | ${scopeDesc}${alertPart}（点击查看实时遥测与 Cookie）`;
  }
}

export function syncOpenSourceModalHealth(syncState) {
  if (!Array.isArray(syncState?.source_alerts)) return;
  sourceAlerts = syncState.source_alerts;
  const modalEl = $("sourceModal");
  if (!modalEl || modalEl.classList.contains("hidden")) return;
  const bySrc = (syncState.source_health && syncState.source_health.by_source) || {};
  sourceCatalog = (sourceCatalog || []).map((item) => {
    const t = bySrc[item.id];
    if (!t) return item;
    const h =
      item.cookie_required && !item.cookie_configured
        ? "needs_cookie"
        : t.state === "healthy"
          ? "ready"
          : t.state;
    return { ...item, health: h, telemetry: t };
  });
  renderSourceModalState();
}

function appendBeikeBrowserLink(result, url) {
  const page = beikeListingPage(url);
  if (!page) return;
  const link = document.createElement("a");
  link.href = page;
  link.dataset.externalLink = "";
  link.target = "_blank";
  link.rel = "noopener noreferrer";
  link.className = "btn btn-ghost btn-xs beike-browser-link";
  link.textContent = "在浏览器查看这些房源 ↗";
  result.append(link);
}

function renderBeikeAccessCheck() {
  const isBeike = getSelectedCookieSource() === "beike";
  const meta = sourceCatalog.find((s) => s.id === "beike");
  const page = beikeVerificationPage(meta);
  const check = beikeAccessCheck;
  if (!isBeike && check?.origin === "editor") check.origin = null;

  const editorBtn = $("btnBeikeAccess");
  if (editorBtn) {
    editorBtn.classList.toggle("hidden", !isBeike);
    editorBtn.dataset.beikeAccess = page ? "last_blocked" : "rent";
    editorBtn.textContent = page ? "用应用验证此页" : "测试整租访问";
  }
  document.querySelectorAll("button[data-beike-access]").forEach((button) => {
    button.disabled = Boolean(check?.pending || cookieTestSource);
  });
  for (const [origin, id] of [
    ["card", "beikeCardAccessResult"],
    ["editor", "beikeEditorAccessResult"],
  ]) {
    const result = $(id);
    if (!result) continue;
    if (check?.origin !== origin) {
      result.className = "cookie-result hidden";
      result.textContent = "";
      continue;
    }
    result.className = `cookie-result ${check.pending ? "" : check.ok ? "is-ok" : "is-err"}`;
    result.textContent = check.message;
    if (check.browserPage) appendBeikeBrowserLink(result, check.browserPage);
    if (origin === "editor" && check.page && check.page === page) {
      result.insertAdjacentHTML("beforeend", beikeVerificationAction(page));
    }
  }
}

async function verifyBeikeAccess(target, origin) {
  if (beikeAccessCheck?.pending || cookieTestSource) return;
  if (origin === "editor" && getSelectedCookieSource() !== "beike") return;
  const request = { target };
  let label = "上次受限的贝壳原页";
  if (target === "rent") {
    request.city = ($("probeCity")?.value || "").trim();
    request.keyword = ($("probeKeyword")?.value || "").trim();
    if (!request.city) {
      showToast("请先填写实测城市");
      $("probeCity")?.focus();
      return;
    }
    label = `${request.city} · ${request.keyword || "全市"} · 整租`;
  } else if (target !== "last_blocked") {
    return;
  }
  const check = { origin, pending: true, message: `正在从应用中查询${label}…` };
  beikeAccessCheck = check;
  if (origin === "editor") {
    clearCookieTestResult();
  }
  syncCookieEditorPanel();

  let statusUpdated = null;
  try {
    const res = await api("/api/sources/beike/verify", {
      method: "POST",
      body: JSON.stringify(request),
    });
    if (beikeAccessCheck !== check) return;
    check.ok = res.attempted === true && res.ok;
    check.message = `${label} · ${beikeCheckMessage(res)}`;
    if (res.status === "needs_cookie") check.browserPage = res.page_url;
    const st = res.source_status;
    if (st) {
      statusUpdated = st;
      sourceCatalog = st.sources || sourceCatalog;
      sourceAlerts = st.alerts || sourceAlerts;
      if (res.status === "needs_verification") {
        check.page = beikeVerificationPage(st.sources?.find((s) => s.id === "beike"));
      }
    }
  } catch (err) {
    if (beikeAccessCheck === check) {
      check.ok = false;
      check.message = `${label} · ${err.message}`;
    }
  } finally {
    check.pending = false;
    if (statusUpdated) {
      applySourceStatusUpdate(statusUpdated);
      renderSourceModalState();
    } else {
      syncCookieEditorPanel();
    }
  }
}

function renderSourceModalState() {
  const draft = sourceDraft;
  if (!draft) return;

  document.querySelectorAll("#sourceStrategyGrid .strategy-card").forEach((card) => {
    const active = card.dataset.strategy === draft.strategy;
    card.classList.toggle("active", active);
    card.setAttribute("aria-checked", String(active));
  });

  if ($("srcMinSamples")) {
    $("srcMinSamples").value = String(draft.min_samples_before_fallback ?? 3);
  }

  const catalogById = new Map((sourceCatalog || []).map((s) => [s.id, s]));
  const box = $("sourceListBox");
  if (!box) return;

  const prio = draft.priority || DEFAULT_SOURCE_PRIORITY;
  const enabledSet = new Set(draft.enabled_sources || []);

  box.innerHTML = prio
    .map((id, idx) => {
      const meta = catalogById.get(id) || {
        id,
        name: SOURCE_LABELS[id] || id,
        tier: isCoreSource(id) ? "core" : "supplement",
        channels: [],
        city_count: 0,
        health: "ready",
        health_note: "",
        description: "",
        cookie_supported: false,
        cookie_required: false,
        cookie_configured: false,
      };
      const core = meta.tier === "core" || isCoreSource(id);
      const tierPill = core
        ? '<span class="source-tier-pill is-core">核心源</span>'
        : '<span class="source-tier-pill is-sup">辅助源</span>';
      const isEnabled = enabledSet.has(id);
      const t = meta.telemetry || {};
      const remSecs = Number(t.cooldown_remaining_secs || 0);
      const remMin = remSecs > 0 ? Math.ceil(remSecs / 60) : 0;
      const healthBadge =
        meta.health === "needs_cookie"
          ? `<span class="tag-pill tag-warn">${meta.cookie_configured ? "需要重新登录" : "需要登录"}</span>`
          : meta.health === "circuit_open"
            ? `<span class="tag-pill tag-warn">已熔断${remMin ? ` · 剩${remMin}分` : ""}</span>`
            : meta.health === "half_open"
              ? '<span class="tag-pill tag-warn">待试探恢复</span>'
              : meta.health === "degraded"
                ? '<span class="tag-pill tag-warn">降级/告警</span>'
                : '<span class="tag-pill tag-ok">正常就绪</span>';
      const cookieChip = meta.cookie_supported
        ? meta.cookie_configured
          ? `<button type="button" class="cookie-chip is-set src-cookie-jump" data-src-id="${escapeHtml(id)}" title="已配置本机 Cookie（点击修改或验证）">🍪 Cookie 已配</button>`
          : meta.cookie_required || meta.health === "needs_cookie"
            ? `<button type="button" class="cookie-chip is-req src-cookie-jump" data-src-id="${escapeHtml(id)}" title="点击立即配置该平台登录 Cookie">🍪 去配 Cookie</button>`
            : `<button type="button" class="cookie-chip src-cookie-jump" data-src-id="${escapeHtml(id)}" title="可选配置本机登录 Cookie">🍪 可配 Cookie</button>`
        : "";
      const chPills = (meta.channels || [])
        .map((ch) => `<span class="source-ch-pill">${escapeHtml(CHANNEL_LABELS[ch] || ch)}</span>`)
        .join("");
      const totalReq = Number(t.total_requests || 0);
      const failCnt = Number(t.error_count || 0) + Number(t.blocked_count || 0);
      const rateTxt = t.success_rate_pct != null ? `${Number(t.success_rate_pct).toFixed(1)}%` : "—";
      const latTxt = t.avg_latency_ms ? `${(t.avg_latency_ms / 1000).toFixed(2)}s` : "—";
      const telStrip =
        totalReq > 0
          ? `<div class="source-tel-strip tabular">
              <span>累计 ${totalReq} 次</span>
              <span>可用率 ${rateTxt}</span>
              <span>均耗时 ${latTxt}</span>
              ${failCnt > 0 ? `<span class="tel-warn">异常/熔断 ${failCnt} 次</span>` : "<span>零失败</span>"}
              ${t.last_ok_at ? `<span>最近成功 ${escapeHtml(String(t.last_ok_at).slice(11, 19))}</span>` : ""}
            </div>`
          : "";
      const lastErrLine = t.last_error
        ? `<div class="source-last-err">最近报错 (${escapeHtml(String(t.last_error_at || "").slice(5, 19))})：${escapeHtml(t.last_error)}</div>`
        : "";

      return `<div class="source-row ${isEnabled ? "" : "is-disabled"}" data-src-id="${escapeHtml(id)}">
        <div class="source-row-rank tabular">#${idx + 1}</div>
        <label class="source-toggle" title="启用或停用该数据源">
          <input type="checkbox" class="src-enable-chk" data-src-id="${escapeHtml(id)}" ${isEnabled ? "checked" : ""} />
        </label>
        <div class="source-row-main">
          <div class="source-row-top">
            <strong>${escapeHtml(meta.name)}</strong>
            ${tierPill}
            <span class="source-city-cnt tabular">${meta.city_count || 0} 城</span>
            ${healthBadge}
            ${cookieChip}
          </div>
          <div class="source-row-desc">${escapeHtml(meta.description || "")}</div>
          ${telStrip}
          ${lastErrLine}
          ${beikeVerificationAction(beikeVerificationPage(meta), true)}
          ${id === "beike" ? '<div class="cookie-result hidden" id="beikeCardAccessResult" role="status"></div>' : ""}
          <div class="source-row-meta">
            <div class="source-ch-list">${chPills}</div>
            <span class="source-health-note">${escapeHtml(meta.health_note || "")}</span>
          </div>
        </div>
        <div class="source-row-order">
          <button type="button" class="btn btn-ghost btn-xs src-move-btn" data-src-id="${escapeHtml(id)}" data-dir="-1" ${idx === 0 ? "disabled" : ""} title="提高优先级">↑</button>
          <button type="button" class="btn btn-ghost btn-xs src-move-btn" data-src-id="${escapeHtml(id)}" data-dir="1" ${idx === prio.length - 1 ? "disabled" : ""} title="降低优先级">↓</button>
        </div>
      </div>`;
    })
    .join("");

  const alertsBox = $("sourceAlertsBox");
  if (alertsBox) {
    const alerts = sourceAlerts || [];
    if (!alerts.length) {
      alertsBox.innerHTML = '<div class="empty-hint" style="padding:4px 0">暂无实时告警，各数据源运行平稳（跨进程定时任务告警亦会自动同步至此）。</div>';
    } else {
      alertsBox.innerHTML =
        `<div class="source-alerts-title">实时与历史数据源健康事件（最新 ${alerts.length} 条）</div>` +
        alerts
          .slice(0, 8)
          .map((a) => {
            const cls = a.level === "error" ? "alert-err" : a.level === "warn" ? "alert-warn" : "alert-info";
            return `<div class="source-alert-item ${cls}">
              <span class="tabular alert-ts">${escapeHtml(String(a.timestamp || "").slice(5, 19))}</span>
              ${renderSourceBadge(a.source_id)}
              <span>${escapeHtml(a.message)}</span>
            </div>`;
          })
          .join("");
    }
  }

  box.querySelectorAll(".src-enable-chk").forEach((chk) => {
    chk.addEventListener("change", () => {
      const sid = chk.dataset.srcId;
      const next = new Set(sourceDraft.enabled_sources || []);
      if (chk.checked) {
        next.add(sid);
      } else {
        if (next.size <= 1) {
          chk.checked = true;
          showToast("至少需保持 1 个数据源处于启用状态");
          return;
        }
        next.delete(sid);
      }
      sourceDraft.enabled_sources = Array.from(next);
      renderSourceModalState();
    });
  });

  box.querySelectorAll(".src-move-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      const sid = btn.dataset.srcId;
      const dir = Number(btn.dataset.dir);
      const list = (sourceDraft.priority || []).slice();
      const i = list.indexOf(sid);
      const j = i + dir;
      if (i < 0 || j < 0 || j >= list.length) return;
      [list[i], list[j]] = [list[j], list[i]];
      sourceDraft.priority = list;
      renderSourceModalState();
    });
  });

  box.querySelectorAll(".src-cookie-jump").forEach((btn) => {
    btn.addEventListener("click", () => {
      const sid = btn.dataset.srcId;
      const sel = $("cookieSourceSelect");
      if (sel && sid) {
        sel.value = sid;
        syncCookieEditorPanel();
      }
      const sec = $("cookieConfigSection");
      if (sec) sec.scrollIntoView({ behavior: "smooth", block: "nearest" });
      const inp = $("cookieInput");
      if ($("cookieLoginDetails")) $("cookieLoginDetails").open = true;
      if (inp) inp.focus();
    });
  });

  syncCookieEditorPanel();
}

function syncCookieEditorPanel() {
  const sel = $("cookieSourceSelect");
  if (!sel) return;
  const sid = getSelectedCookieSource();
  const meta = (sourceCatalog || []).find((s) => s.id === sid);
  const pill = $("cookieStatusPill");
  const prev = $("cookiePreviewText");
  const clearBtn = $("btnClearCookie");
  const testBtn = $("btnTestCookie");
  const help = $("cookieHelpText");
  const input = $("cookieInput");
  const details = $("cookieLoginDetails");
  const isBeike = sid === "beike";
  const result = $("cookieTestResult");
  if (result?.dataset.testSource && result.dataset.testSource !== sid) {
    clearCookieTestResult();
  }
  const action = result?.querySelector(".beike-verification");
  if (action && action.querySelector("a").getAttribute("href") !== beikeVerificationPage(meta)) {
    action.remove();
  }
  if (input) {
    if (input.dataset.source !== sid) {
      input.value = "";
      input.dataset.source = sid;
      if (details) details.open = !isBeike;
    }
    input.placeholder =
      isBeike
        ? "每行一项，例如 city=fz"
        : "在浏览器登录官网后按 F12 → Network → 任选该站点请求 → 复制 Request Headers 中的 Cookie 值粘贴至此…";
  }
  if ($("btnOpenCookieLogin")) $("btnOpenCookieLogin").textContent = isBeike ? "打开贝壳官网 ↗" : "打开官网登录页 ↗";
  const needsLogin = meta && (meta.health === "needs_cookie" || meta.cookie_required);
  const savedError = isBeike && meta?.cookie_config_error;
  if (testBtn) {
    testBtn.disabled = Boolean(cookieTestSource || (sid === "beike" && beikeAccessCheck?.pending));
    testBtn.textContent = cookieTestSource ? "验证中…" : sid === "beike" ? "测试二手房访问" : "验证当前 Cookie";
  }
  if (help) {
    help.textContent =
      isBeike
        ? "每行填一项“名称=值”，也支持名称和值两列。带有域名（Domain）或到期时间（Expires）的整行内容是网站给浏览器的保存说明。"
        : "Cookie 保存在本机 data/home_viewer.db。站点要求重新登录时，请更新已保存的 Cookie。";
  }
  if (pill) {
    if (savedError) {
      pill.className = "tag-pill tag-warn";
      pill.textContent = "已忽略上次保存的内容";
    } else if (meta && meta.cookie_configured) {
      if (meta.health === "needs_cookie") {
        pill.className = "tag-pill tag-warn";
        pill.textContent = isBeike ? "请更新登录信息" : "已配置 · 可能过期";
      } else {
        pill.className = isBeike ? "tag-pill tag-muted" : "tag-pill tag-ok";
        pill.textContent = isBeike ? "已保存登录信息" : "已配置本机 Cookie";
      }
    } else if (needsLogin) {
      pill.className = "tag-pill tag-warn";
      pill.textContent = isBeike ? "应用需要登录" : "未配置 · 需要登录";
    } else {
      pill.className = "tag-pill tag-muted";
      pill.textContent = isBeike ? "访客" : "未配置（匿名）";
    }
  }
  if (prev) {
    prev.textContent = isBeike
      ? savedError || (needsLogin ? "浏览器里的登录只对浏览器生效。" : "")
      : meta && meta.cookie_configured
        ? `已保存摘要：${meta.cookie_preview || "***"}（${meta.cookie_len || 0} 字符）`
        : needsLogin
          ? "请在官网登录后配置本人的 Cookie"
          : "当前使用公开匿名访问。粘贴登录后 Cookie 可提升批量配额";
  }
  if (clearBtn) {
    clearBtn.disabled = !meta?.cookie_configured && !savedError;
  }
  renderBeikeAccessCheck();
}

async function handleSaveCookie() {
  const sid = getSelectedCookieSource();
  const raw = (($("cookieInput") && $("cookieInput").value) || "").trim();
  if (!raw) {
    showToast("请先填写登录信息");
    return;
  }
  const btn = $("btnSaveCookie");
  const resEl = $("cookieTestResult");
  btn.disabled = true;
  btn.textContent = "保存中…";
  try {
    const st = await api("/api/sources/cookies", {
      method: "POST",
      body: JSON.stringify({ source_id: sid, cookie: raw }),
    });
    sourceCatalog = st.sources || [];
    sourceAlerts = st.alerts || [];
    clearEditorBeikeCheck();
    if ($("cookieInput")) $("cookieInput").value = "";
    renderSourceModalState();
    applySourceStatusUpdate(st);
    if (resEl && getSelectedCookieSource() === sid) {
      resEl.dataset.testSource = sid;
      resEl.className = sid === "beike" ? "cookie-result" : "cookie-result is-ok";
      resEl.textContent = sid === "beike"
        ? "登录信息已保存在本机。请点上方的房源测试按钮，确认应用能否读到房源。"
        : "已保存，请点击「验证当前 Cookie」。";
    }
    showToast(`已保存${SOURCE_LABELS[sid] || sid}登录信息`);
  } catch (err) {
    clearEditorBeikeCheck();
    renderBeikeAccessCheck();
    if (resEl && getSelectedCookieSource() === sid) {
      resEl.dataset.testSource = sid;
      resEl.className = "cookie-result is-err";
      resEl.textContent = sid === "beike"
        ? `登录信息未保存。${err.message} 也可以点「打开贝壳官网」在浏览器里看房。`
        : `保存失败：${err.message}`;
    }
    showToast(sid === "beike" ? "贝壳登录信息未保存。" : `保存失败：${err.message}`);
  } finally {
    btn.disabled = false;
    btn.textContent = "保存登录信息";
  }
}

async function handleClearCookie() {
  const sid = getSelectedCookieSource();
  const btn = $("btnClearCookie");
  const resEl = $("cookieTestResult");
  btn.disabled = true;
  try {
    const st = await api("/api/sources/cookies", {
      method: "POST",
      body: JSON.stringify({ source_id: sid, cookie: "" }),
    });
    sourceCatalog = st.sources || [];
    sourceAlerts = st.alerts || [];
    clearEditorBeikeCheck();
    if ($("cookieInput")) $("cookieInput").value = "";
    renderSourceModalState();
    applySourceStatusUpdate(st);
    if (resEl && getSelectedCookieSource() === sid) {
      resEl.dataset.testSource = sid;
      resEl.className = "cookie-result";
      resEl.textContent = `已清除${SOURCE_LABELS[sid] || sid}的本机登录信息。`;
    }
    showToast(`已清除${SOURCE_LABELS[sid] || sid}登录信息`);
  } catch (err) {
    showToast(`清除失败：${err.message}`);
  } finally {
    syncCookieEditorPanel();
  }
}

async function handleTestCookie() {
  const sid = getSelectedCookieSource();
  if (cookieTestSource || (sid === "beike" && beikeAccessCheck?.pending)) return;
  cookieTestSource = sid;
  clearEditorBeikeCheck();
  renderBeikeAccessCheck();
  const city = (($("probeCity") && $("probeCity").value) || "福州").trim();
  const enteredKeyword = ($("probeKeyword")?.value || "").trim();
  const keyword = sid === "beike" ? enteredKeyword : enteredKeyword || "中海寰宇";
  const btn = $("btnTestCookie");
  const resEl = $("cookieTestResult");
  btn.disabled = true;
  btn.textContent = "验证中…";
  if (resEl) {
    resEl.dataset.testSource = sid;
    resEl.className = "cookie-result";
    resEl.textContent = `正在查询 ${SOURCE_LABELS[sid] || sid} 的二手房（${city} · ${keyword || "全市"}）…`;
  }
  try {
    const res = await api("/api/sources/cookies/test", {
      method: "POST",
      body: JSON.stringify({ source_id: sid, city, keyword }),
    });
    if (res.source_status) {
      sourceCatalog = res.source_status.sources || sourceCatalog;
      sourceAlerts = res.source_status.alerts || sourceAlerts;
      renderSourceModalState();
      applySourceStatusUpdate(res.source_status);
    }
    const beike = sid === "beike";
    const ok = res.ok && (!beike || res.attempted === true);
    if (resEl?.dataset.testSource === sid) {
      resEl.className = `cookie-result ${ok ? "is-ok" : "is-err"}`;
      resEl.textContent = beike ? beikeCheckMessage(res) : res.message || (ok ? "验证通过" : "验证未通过");
      if (beike && res.status === "needs_cookie") appendBeikeBrowserLink(resEl, res.page_url);
      if (beike && res.source_id === sid && res.attempted === true && !ok && res.status === "blocked") {
        const source = res.source_status?.sources?.find((s) => s.id === sid);
        const page = beikeVerificationPage(source);
        if (page) resEl.insertAdjacentHTML("beforeend", beikeVerificationAction(page));
      }
    }
    const outcome =
      beike && res.attempted === false
        ? "已跳过请求"
        : beike && res.status === "empty" && ok
          ? "页面显示无匹配房源"
          : ok
            ? "验证通过"
            : "验证未通过";
    showToast(`${SOURCE_LABELS[sid] || sid} ${outcome}`);
  } catch (err) {
    if (resEl?.dataset.testSource === sid) {
      resEl.className = "cookie-result is-err";
      resEl.textContent = `验证请求异常：${err.message}`;
    }
    showToast(`验证失败：${err.message}`);
  } finally {
    cookieTestSource = "";
    syncCookieEditorPanel();
  }
}

function handleOpenCookieLogin() {
  const sid = getSelectedCookieSource();
  const meta = (sourceCatalog || []).find((s) => s.id === sid);
  const fallbackUrls = {
    beike: "https://fz.ke.com/ershoufang/",
    anjuke: "https://m.anjuke.com/fz/sale/",
    wuba: "https://m.58.com/fz/ershoufang/",
    xingfuli: "https://m.xflapp.com/",
    fang: "https://m.fang.com/",
  };
  const url = (meta && meta.login_url) || fallbackUrls[sid] || "https://fz.ke.com/";
  openExternalUrl(url);
}

export async function openSourceModal() {
  beikeAccessCheck = null;
  clearCookieTestResult();
  renderBeikeAccessCheck();
  openModal("sourceModal");
  if (hooks.loadCityDatalist) hooks.loadCityDatalist();
  const item = getSelectedItem();
  if (item && item.community) {
    if ($("probeCity")) $("probeCity").value = item.community.city || "福州";
    if ($("probeKeyword")) {
      $("probeKeyword").value = item.community.search_keyword || item.community.display_name || "中海寰宇";
    }
  }
  try {
    const st = await api("/api/sources");
    sourceCatalog = st.sources || [];
    sourceAlerts = st.alerts || (st.telemetry && st.telemetry.alerts) || [];
    sourceDraft = {
      strategy: (st.config && st.config.strategy) || "xingfuli",
      priority: ((st.config && st.config.priority) || DEFAULT_SOURCE_PRIORITY).slice(),
      enabled_sources: ((st.config && st.config.enabled_sources) || DEFAULT_SOURCE_PRIORITY).slice(),
      min_samples_before_fallback: (st.config && st.config.min_samples_before_fallback) || 3,
    };
    const ckSel = $("cookieSourceSelect");
    if (ckSel && Array.from(ckSel.options).some((o) => o.value === sourceDraft.strategy)) {
      ckSel.value = sourceDraft.strategy;
    }
    beikeAccessCheck = null;
    clearCookieTestResult();
    renderSourceModalState();
    applySourceStatusUpdate(st);
  } catch (err) {
    $("sourceListBox").innerHTML = `<div class="empty-hint" style="color:var(--warn)">读取数据源配置失败：${escapeHtml(err.message)}</div>`;
  }
}

async function handleSaveSources() {
  if (!sourceDraft) return;
  const btn = $("btnSaveSources");
  btn.disabled = true;
  btn.textContent = "保存中…";
  try {
    const minSamples = Math.max(1, Math.min(20, Number(($("srcMinSamples") && $("srcMinSamples").value) || 3)));
    const st = await api("/api/sources", {
      method: "POST",
      body: JSON.stringify({
        strategy: sourceDraft.strategy,
        priority: sourceDraft.priority,
        enabled_sources: sourceDraft.enabled_sources,
        min_samples_before_fallback: minSamples,
      }),
    });
    sourceCatalog = st.sources || [];
    sourceAlerts = st.alerts || [];
    sourceDraft = {
      strategy: st.config.strategy,
      priority: st.config.priority.slice(),
      enabled_sources: st.config.enabled_sources.slice(),
      min_samples_before_fallback: st.config.min_samples_before_fallback,
    };
    renderSourceModalState();
    applySourceStatusUpdate(st);
    if (hooks.onOverviewRefresh) await hooks.onOverviewRefresh(true);
    showToast(`已切换数据源策略为「${STRATEGY_LABELS[st.config.strategy] || st.config.strategy}」，下次采集立即生效`);
  } catch (err) {
    showToast(`保存数据源配置失败：${err.message}`);
  } finally {
    btn.disabled = false;
    btn.textContent = "保存数据源配置";
  }
}

async function handleResetBreakers(clearStats = false) {
  try {
    const st = await api("/api/sources", {
      method: "POST",
      body: JSON.stringify({ reset_breakers: true, clear_stats: Boolean(clearStats) }),
    });
    sourceCatalog = st.sources || [];
    sourceAlerts = st.alerts || [];
    renderSourceModalState();
    applySourceStatusUpdate(st);
    if (hooks.onOverviewRefresh) await hooks.onOverviewRefresh(true);
    showToast(clearStats ? "已清空遥测统计与告警记录并重置熔断" : "已重置所有数据源的限流/熔断状态");
  } catch (err) {
    showToast(`重置失败：${err.message}`);
  }
}

async function handleRunSourceProbe() {
  const city = (($("probeCity") && $("probeCity").value) || "").trim();
  const keyword = (($("probeKeyword") && $("probeKeyword").value) || "").trim();
  const box = $("sourceProbeResults");
  if (!city || !keyword) {
    showToast("请先填写实测城市和小区关键词");
    return;
  }
  const btn = $("btnRunSourceProbe");
  btn.disabled = true;
  btn.textContent = "全源实测中…";
  box.innerHTML = `<div class="empty-hint">正在分平台礼貌探测「${escapeHtml(city)} · ${escapeHtml(keyword)}」在房天下 / 幸福里 / 917房产网 / 我爱我家 / 贝壳找房 / 安居客 / 58同城 / 链家体量的实时房源与报价（约 4~10 秒）…</div>`;

  try {
    const res = await api("/api/sources/probe", {
      method: "POST",
      body: JSON.stringify({ city, keyword }),
    });
    if (res.telemetry) {
      sourceAlerts = res.telemetry.alerts || sourceAlerts;
      const stFresh = await api("/api/sources").catch(() => null);
      if (stFresh) {
        sourceCatalog = stFresh.sources || sourceCatalog;
        sourceAlerts = stFresh.alerts || sourceAlerts;
        renderSourceModalState();
        applySourceStatusUpdate(stFresh);
      }
    }
    const rows = res.results || [];
    if (!rows.length) {
      box.innerHTML = '<div class="empty-hint">未返回探测结果</div>';
      return;
    }

    const statusPill = (st) => {
      if (st === "ok") return '<span class="tag-pill tag-ok">可用</span>';
      if (st === "empty") return '<span class="tag-pill tag-muted">无匹配</span>';
      if (st === "needs_cookie") return '<span class="tag-pill tag-warn">需配置 Cookie</span>';
      if (st === "unsupported_city") return '<span class="tag-pill tag-muted">城市未覆盖</span>';
      if (st === "blocked") return '<span class="tag-pill tag-warn">风控熔断</span>';
      return '<span class="tag-pill tag-warn">异常</span>';
    };

    box.innerHTML = `<table class="data-table">
      <thead>
        <tr>
          <th>数据源</th>
          <th>状态</th>
          <th class="num-col">耗时</th>
          <th class="num-col">二手房 (匹配 / 中位)</th>
          <th class="num-col">整租 (匹配 / 中位)</th>
          <th class="num-col">小区基准价</th>
          <th>说明</th>
        </tr>
      </thead>
      <tbody>
        ${rows
          .map((r) => {
            const isLj = r.id === "lianjia_beike";
            const saleCell = isLj
              ? r.sale_matched != null
                ? `在售 ${r.sale_matched} 套`
                : "—"
              : r.sale_matched === null || r.sale_matched === undefined
                ? "不支持"
                : r.sale_matched > 0
                  ? `<strong>${r.sale_matched}</strong>/${r.sale_raw} · ${r.sale_unit_median ? fmt(r.sale_unit_median, 0, "元/㎡") : "—"}`
                  : `0/${r.sale_raw ?? 0}`;
            const rentCell = isLj
              ? r.rent_matched != null
                ? `在租 ${r.rent_matched} 套`
                : "—"
              : r.rent_matched === null || r.rent_matched === undefined
                ? "—"
                : r.rent_matched > 0
                  ? `<strong>${r.rent_matched}</strong>/${r.rent_raw} · ${r.rent_unit_median ? fmt(r.rent_unit_median, 2, "元/㎡·月") : "—"}`
                  : `0/${r.rent_raw ?? 0}`;
            const bmCell = r.benchmark_price_sqm ? fmt(r.benchmark_price_sqm, 0, " 元/㎡") : "—";
            return `<tr>
              <td><strong>${escapeHtml(r.name)}</strong></td>
              <td>${statusPill(r.status)}</td>
              <td class="num-col tabular">${r.latency_ms ? `${(r.latency_ms / 1000).toFixed(2)}s` : "—"}</td>
              <td class="num-col tabular">${saleCell}</td>
              <td class="num-col tabular">${rentCell}</td>
              <td class="num-col tabular">${bmCell}</td>
              <td style="color:var(--ink-secondary);max-width:220px;font-size:12px;">${escapeHtml(r.note || "—")}</td>
            </tr>`;
          })
          .join("")}
      </tbody>
    </table>`;
  } catch (err) {
    box.innerHTML = `<div class="empty-hint" style="color:var(--warn)">探测失败：${escapeHtml(err.message)}</div>`;
  } finally {
    btn.disabled = false;
    btn.textContent = "立即全源实测";
  }
}

export function bindSourceEvents({ onOverviewRefresh, loadCityDatalist } = {}) {
  hooks = {
    onOverviewRefresh: onOverviewRefresh || null,
    loadCityDatalist: loadCityDatalist || null,
  };

  if ($("btnOpenSources")) $("btnOpenSources").addEventListener("click", openSourceModal);
  if ($("syncAlertBadge")) $("syncAlertBadge").addEventListener("click", openSourceModal);
  if ($("sourceStrategyGrid")) {
    $("sourceStrategyGrid").querySelectorAll(".strategy-card").forEach((card) => {
      card.addEventListener("click", () => {
        if (!sourceDraft) return;
        sourceDraft.strategy = card.dataset.strategy;
        renderSourceModalState();
      });
    });
  }
  if ($("btnSaveSources")) $("btnSaveSources").addEventListener("click", handleSaveSources);
  if ($("btnResetBreakers")) $("btnResetBreakers").addEventListener("click", () => handleResetBreakers(false));
  if ($("btnClearSourceStats")) $("btnClearSourceStats").addEventListener("click", () => handleResetBreakers(true));
  if ($("cookieSourceSelect")) $("cookieSourceSelect").addEventListener("change", syncCookieEditorPanel);
  if ($("btnSaveCookie")) $("btnSaveCookie").addEventListener("click", handleSaveCookie);
  if ($("btnClearCookie")) $("btnClearCookie").addEventListener("click", handleClearCookie);
  if ($("btnTestCookie")) $("btnTestCookie").addEventListener("click", handleTestCookie);
  if ($("sourceModal")) {
    $("sourceModal").addEventListener("click", (event) => {
      const button = event.target.closest("button[data-beike-access]");
      if (button && !button.disabled) {
        verifyBeikeAccess(button.dataset.beikeAccess, button.closest("#sourceListBox") ? "card" : "editor");
      }
    });
  }
  if ($("btnOpenCookieLogin")) $("btnOpenCookieLogin").addEventListener("click", handleOpenCookieLogin);
  if ($("btnRunSourceProbe")) $("btnRunSourceProbe").addEventListener("click", handleRunSourceProbe);
  if ($("probeCity") && hooks.loadCityDatalist) {
    $("probeCity").addEventListener("input", (ev) => hooks.loadCityDatalist(ev.target.value));
  }
  if ($("probeKeyword")) {
    $("probeKeyword").addEventListener("keydown", (ev) => {
      if (ev.key === "Enter") {
        ev.preventDefault();
        handleTestCookie();
      }
    });
  }
  if ($("probePresetChips")) {
    $("probePresetChips").querySelectorAll("[data-probe-city]").forEach((chip) => {
      chip.addEventListener("click", () => {
        if ($("probeCity")) $("probeCity").value = chip.dataset.probeCity || "福州";
        if ($("probeKeyword")) $("probeKeyword").value = chip.dataset.probeKw || "中海寰宇";
        handleRunSourceProbe();
      });
    });
  }
}
