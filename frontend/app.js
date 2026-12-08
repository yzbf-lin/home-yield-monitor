(() => {
  const state = {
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
    trendMetric: "annual_yield_pct",
    auditTab: "sale",
    includeExcluded: false,
    syncPollTimer: null,
    toastTimer: null,
    themeMode: "light",
    themePalette: "tailwind-emerald",
    themeTransitionTimer: null,
    openDesktopMenu: null,
    windowMaximized: false,
    windowPinned: false,
    addModalTab: "single",
    expandCandidates: [],
    sourceDraft: null,
    sourceCatalog: [],
    sourceAlerts: [],
    beikeAccessCheck: null,
    cookieTestSource: "",
    updateStatus: null,
    updateOperation: null,
    updatePollTimer: null,
  };

  const THEME_PALETTES = [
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

  const THEME_CHROME_COLORS = window.__HV_THEME_CHROME || {};

  const MODAL_IDS = [
    "addModal",
    "editModal",
    "scheduleModal",
    "desktopModal",
    "sourceModal",
    "installUpdateModal",
  ];

  const DEFAULT_SOURCE_PRIORITY = [
    "beike",
    "xingfuli",
    "fang",
    "917fc",
    "5i5j",
    "anjuke",
    "wuba",
  ];

  const MARKET_SCOPE_ORDER = ["鼓楼区", "台江区", "仓山区", "晋安区", "高新区", "全城"];

  const REDUCED_MOTION =
    window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

  const SEGMENT_LABELS = {
    all: "全部房源",
    apartment: "公寓 / SOHO",
    residential: "普通住宅",
    villa: "别墅",
  };

  const SOURCE_LABELS = {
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

  const STRATEGY_LABELS = {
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

  const CHANNEL_LABELS = {
    sale: "二手房",
    rent: "整租",
    benchmark: "基准价",
    search: "检索",
    hot_districts: "区域热门",
  };

  function canonicalSourceId(raw) {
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

  function renderSourceBadge(raw, compact = false) {
    const cid = canonicalSourceId(raw);
    const label = SOURCE_LABELS[raw] || SOURCE_LABELS[cid] || raw || "未知";
    const xs = compact ? " source-badge-xs" : "";
    return `<span class="source-badge src-${escapeHtml(cid)}${xs}">${escapeHtml(label)}</span>`;
  }

  function getSnapshotSources(snap) {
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

  function renderSourceListBadges(ids, { compact = false, maxShow = 3, title = "" } = {}) {
    if (!ids || !ids.length) return "";
    const pills = ids.slice(0, maxShow).map((id) => renderSourceBadge(id, compact));
    if (ids.length > maxShow) {
      const xs = compact ? " source-badge-xs" : "";
      pills.push(`<span class="source-badge src-other${xs}">+${ids.length - maxShow}</span>`);
    }
    const titleAttr = title ? ` title="${escapeHtml(title)}"` : "";
    return `<span class="source-badge-group"${titleAttr}>${pills.join("")}</span>`;
  }

  function renderSnapshotSourceBadges(snap, compact = false) {
    const info = getSnapshotSources(snap);
    return renderSourceListBadges(info.all, {
      compact,
      maxShow: compact ? 2 : 4,
      title: info.title,
    });
  }

  const EXCLUDED_LABELS = {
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

  const $ = (id) => document.getElementById(id);

  function showToast(msg) {
    const el = $("toast");
    el.textContent = msg;
    el.classList.remove("hidden");
    clearTimeout(state.toastTimer);
    state.toastTimer = setTimeout(() => el.classList.add("hidden"), 3400);
  }

  function getTauriInvoke() {
    if (window.__TAURI__ && window.__TAURI__.core && typeof window.__TAURI__.core.invoke === "function") {
      return window.__TAURI__.core.invoke;
    }
    if (window.__TAURI_INTERNALS__ && typeof window.__TAURI_INTERNALS__.invoke === "function") {
      return window.__TAURI_INTERNALS__.invoke;
    }
    return null;
  }

  function isTauriApp() {
    return Boolean(getTauriInvoke());
  }

  async function tauriDispatch(url, opts = {}) {
    const invoke = getTauriInvoke();
    const method = (opts.method || "GET").toUpperCase();
    const parsed = new URL(url, "http://tauri.localhost");
    const path = parsed.pathname;
    const sp = parsed.searchParams;
    let body = {};
    if (opts.body) {
      try {
        body = typeof opts.body === "string" ? JSON.parse(opts.body) : opts.body;
      } catch {
        body = {};
      }
    }

    if (method === "GET") {
      if (path === "/api/overview") {
        const days = sp.get("days") ? Number(sp.get("days")) : 30;
        return invoke("get_overview", { days });
      }
      if (path === "/api/cities") {
        const q = sp.get("q") || "";
        const limit = sp.get("limit") ? Number(sp.get("limit")) : 40;
        return invoke("cmd_list_cities", { q, limit });
      }
      if (path === "/api/search") {
        return invoke("search_communities", {
          city: sp.get("city") || "",
          keyword: sp.get("keyword") || "",
          source: sp.get("source") || null,
        });
      }
      if (path === "/api/sources") {
        return invoke("get_source_config");
      }
      if (path === "/api/districts/hot") {
        return invoke("discover_district_hot", {
          city: sp.get("city") || "福州",
          district: sp.get("district") || "",
          limit: sp.get("limit") ? Number(sp.get("limit")) : 20,
        });
      }
      let m = path.match(/^\/api\/communities\/(\d+)\/history$/);
      if (m) {
        return invoke("get_community_history", {
          communityId: Number(m[1]),
          days: sp.get("days") ? Number(sp.get("days")) : 90,
        });
      }
      m = path.match(/^\/api\/communities\/(\d+)\/listings$/);
      if (m) {
        const inc = sp.get("include_excluded");
        return invoke("get_community_listings", {
          communityId: Number(m[1]),
          date: sp.get("date") || null,
          listingType: sp.get("type") || null,
          includeExcluded: inc === "1" || inc === "true",
        });
      }
      if (path === "/api/sync/status") {
        return invoke("get_sync_status");
      }
      if (path === "/api/schedule") {
        return invoke("get_schedule_status");
      }
      if (path === "/api/desktop/status") {
        return invoke("cmd_get_desktop_status");
      }
      if (path === "/api/app/update") {
        return invoke("get_app_update_status");
      }
    } else if (method === "POST") {
      if (path === "/api/communities") {
        return invoke("add_community", { payload: body });
      }
      if (path === "/api/communities/batch") {
        return invoke("batch_add_communities", { payload: body });
      }
      if (path === "/api/sync") {
        return invoke("start_sync", {
          communityId: body.community_id != null ? Number(body.community_id) : null,
          district: body.district || null,
          communityIds: Array.isArray(body.community_ids) ? body.community_ids.map(Number) : null,
          force: body.force !== undefined ? Boolean(body.force) : true,
        });
      }
      if (path === "/api/history/sync") {
        return invoke("sync_market_history", {
          force: body.force !== undefined ? Boolean(body.force) : true,
        });
      }
      if (path === "/api/sources") {
        return invoke("update_source_config", { payload: body });
      }
      if (path === "/api/sources/cookies") {
        return invoke("update_source_cookies", { payload: body });
      }
      if (path === "/api/sources/cookies/test") {
        return invoke("test_source_cookie", {
          sourceId: body.source_id || "",
          city: body.city || null,
          keyword: body.keyword || null,
        });
      }
      if (path === "/api/sources/beike/verify") {
        return invoke("verify_beike_access", {
          target: body.target,
          city: body.city ?? null,
          keyword: body.keyword ?? null,
        });
      }
      if (path === "/api/sources/probe") {
        return invoke("probe_sources", {
          city: body.city || "",
          keyword: body.keyword || "",
        });
      }
      if (path === "/api/schedule") {
        return invoke("manage_schedule", { payload: body });
      }
      if (path === "/api/desktop/shortcut") {
        return invoke("manage_desktop_shortcut", { payload: body });
      }
      if (path === "/api/app/update/check") {
        return invoke("check_app_update");
      }
      if (path === "/api/app/update/download") {
        return invoke("download_app_update");
      }
      if (path === "/api/app/update/install") {
        return invoke("install_app_update");
      }
    } else if (method === "PATCH") {
      const m = path.match(/^\/api\/communities\/(\d+)$/);
      if (m) {
        return invoke("update_community", {
          communityId: Number(m[1]),
          fields: body,
        });
      }
    } else if (method === "DELETE") {
      const m = path.match(/^\/api\/communities\/(\d+)$/);
      if (m) {
        return invoke("delete_community", { communityId: Number(m[1]) });
      }
    }

    throw new Error(`未匹配的原生指令路由: ${method} ${path}`);
  }

  async function api(url, opts = {}) {
    if (isTauriApp()) {
      try {
        return await tauriDispatch(url, opts);
      } catch (err) {
        const msg = typeof err === "string" ? err : err && err.message ? err.message : String(err);
        throw new Error(msg);
      }
    }
    const res = await fetch(url, {
      headers: { "Content-Type": "application/json", ...(opts.headers || {}) },
      ...opts,
    });
    const text = await res.text();
    let data = {};
    try {
      data = text ? JSON.parse(text) : {};
    } catch {
      data = { raw: text };
    }
    if (!res.ok) {
      throw new Error(data.error || `请求失败 (${res.status})`);
    }
    return data;
  }

  function fmt(val, digits = 1, suffix = "") {
    if (val === null || val === undefined || Number.isNaN(Number(val))) return "—";
    const num = Number(val);
    return (
      num.toLocaleString("zh-CN", {
        minimumFractionDigits: digits,
        maximumFractionDigits: digits,
      }) + suffix
    );
  }

  function median(nums) {
    const arr = nums.filter((v) => v !== null && v !== undefined && !Number.isNaN(Number(v))).map(Number).sort((a, b) => a - b);
    if (!arr.length) return null;
    const mid = Math.floor(arr.length / 2);
    return arr.length % 2 ? arr[mid] : (arr[mid - 1] + arr[mid]) / 2;
  }

  function escapeHtml(str) {
    return String(str ?? "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function bindSpecularSurfaces() {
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

  function updateSegmentedGlider(containerId) {
    const wrap = $(containerId);
    if (!wrap) return;
    const glider = wrap.querySelector(".seg-glider");
    const active = wrap.querySelector(".seg-btn.active");
    if (!glider || !active) return;
    if (wrap.offsetWidth === 0) return;
    glider.style.width = `${active.offsetWidth}px`;
    glider.style.transform = `translateX(${active.offsetLeft - 3}px)`;
  }

  function updateAllGliders() {
    requestAnimationFrame(() => {
      updateSegmentedGlider("macroTrendTabs");
      updateSegmentedGlider("detailSubTabs");
      updateSegmentedGlider("addModeTabs");
      updateSegmentedGlider("lbSortTabs");
      updateSegmentedGlider("trendMetricTabs");
      updateSegmentedGlider("themeModeTabs");
    });
  }

  const systemDarkQuery =
    window.matchMedia ? window.matchMedia("(prefers-color-scheme: dark)") : null;

  function resolveThemeMode(mode) {
    if (mode === "system") {
      return systemDarkQuery && systemDarkQuery.matches ? "dark" : "light";
    }
    return mode === "dark" ? "dark" : "light";
  }

  function findPalette(paletteId) {
    return THEME_PALETTES.find((p) => p.id === paletteId) || THEME_PALETTES[0];
  }

  function renderPaletteGrid() {
    const grid = $("paletteGrid");
    if (!grid) return;
    const resolved = resolveThemeMode(state.themeMode);
    grid.innerHTML = THEME_PALETTES.map((p) => {
      const active = p.id === state.themePalette;
      const dots = (resolved === "dark" ? p.darkSwatches : p.lightSwatches)
        .map((hex) => `<span class="palette-dot" style="background:${hex}"></span>`)
        .join("");
      return `<button type="button" class="palette-card ${active ? "active" : ""}" data-palette-id="${p.id}" role="radio" aria-checked="${active ? "true" : "false"}">
        <div class="palette-card-top">
          <span class="palette-dots" aria-hidden="true">${dots}</span>
          <span class="palette-check" aria-hidden="true">✓</span>
        </div>
        <span class="palette-name">${escapeHtml(p.name)}</span>
        <span class="palette-source">${escapeHtml(p.source)}</span>
      </button>`;
    }).join("");

    grid.querySelectorAll(".palette-card").forEach((btn) => {
      btn.addEventListener("click", (ev) => {
        ev.stopPropagation();
        const pid = btn.dataset.paletteId;
        if (pid === state.themePalette) return;
        applyTheme(state.themeMode, pid, { animate: true, notify: true });
      });
    });
  }

  function applyTheme(mode, paletteId, opts = {}) {
    const safeMode = ["light", "dark", "system"].includes(mode) ? mode : "light";
    const pal = findPalette(paletteId);
    const resolved = resolveThemeMode(safeMode);

    state.themeMode = safeMode;
    state.themePalette = pal.id;

    const root = document.documentElement;
    if (opts.animate && !REDUCED_MOTION) {
      root.classList.add("theme-transitioning");
      clearTimeout(state.themeTransitionTimer);
      state.themeTransitionTimer = setTimeout(() => {
        root.classList.remove("theme-transitioning");
      }, 360);
    }

    root.dataset.themeMode = safeMode;
    root.dataset.theme = resolved;
    root.dataset.palette = pal.id;

    const metaTheme = $("metaThemeColor");
    if (metaTheme) {
      metaTheme.setAttribute(
        "content",
        THEME_CHROME_COLORS[`${pal.id}:${resolved}`] || (resolved === "dark" ? "#020618" : "#f1f5f9")
      );
    }
    const tauriInvoke = getTauriInvoke();
    if (tauriInvoke) {
      tauriInvoke("set_window_theme", { theme: resolved }).catch(() => {});
    }

    try {
      localStorage.setItem("hv_theme_mode", safeMode);
      localStorage.setItem("hv_theme_palette", pal.id);
    } catch {
    }

    const labelEl = $("activePaletteLabel");
    if (labelEl) labelEl.textContent = pal.short;

    const badgeEl = $("themeResolvedBadge");
    if (badgeEl) {
      badgeEl.textContent =
        safeMode === "system"
          ? `跟随系统（当前${resolved === "dark" ? "深色" : "亮色"}）`
          : resolved === "dark"
            ? "深色模式"
            : "亮色模式";
    }

    const quickBtn = $("btnThemeQuickToggle");
    if (quickBtn) {
      quickBtn.title = resolved === "dark" ? "切换为亮色主题" : "切换为深色主题";
      quickBtn.setAttribute("aria-label", quickBtn.title);
    }

    document.querySelectorAll("#themeModeTabs .seg-btn").forEach((btn) => {
      const active = btn.dataset.tmode === safeMode;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-selected", String(active));
    });
    updateSegmentedGlider("themeModeTabs");
    renderPaletteGrid();
    syncSettingsAppearanceUI();

    if (opts.notify) {
      showToast(`已切换：${pal.name} · ${resolved === "dark" ? "深色" : "亮色"}（${pal.source}）`);
    }
  }

  function toggleLightDark() {
    const next = resolveThemeMode(state.themeMode) === "dark" ? "light" : "dark";
    applyTheme(next, state.themePalette, { animate: true, notify: true });
  }

  function setThemePopoverOpen(open) {
    const pop = $("themePopover");
    const btn = $("btnThemePopover");
    if (!pop || !btn) return;
    pop.classList.toggle("hidden", !open);
    btn.setAttribute("aria-expanded", open ? "true" : "false");
    if (open) {
      requestAnimationFrame(() => updateSegmentedGlider("themeModeTabs"));
    }
  }

  function isDesktopMode() {
    return (
      isTauriApp() ||
      document.documentElement.classList.contains("is-desktop") ||
      (window.location.search && window.location.search.includes("mode=desktop")) ||
      (window.matchMedia && window.matchMedia("(display-mode: standalone)").matches)
    );
  }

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
      if (activeEl) activeEl.scrollIntoView({ block: "nearest", behavior: REDUCED_MOTION ? "auto" : "smooth" });
    });
  }

  function anyModalOpen() {
    return MODAL_IDS.some((id) => {
      const el = $(id);
      return el && !el.classList.contains("hidden");
    });
  }

  function parseKeywordList(raw) {
    return String(raw || "")
      .split(/[,，]/)
      .map((x) => x.trim())
      .filter(Boolean);
  }

  function openExternalUrl(url) {
    if (!url || !/^https?:\/\//i.test(url)) return;
    const invoke = getTauriInvoke();
    if (invoke) {
      invoke("open_external_url", { url }).catch(() => window.open(url, "_blank", "noopener,noreferrer"));
    } else {
      window.open(url, "_blank", "noopener,noreferrer");
    }
  }

  function formatBytes(bytes) {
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
    requestAnimationFrame(() => updateSegmentedGlider("addModeTabs"));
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

  function initTheme() {
    if (isDesktopMode()) {
      document.documentElement.classList.add("is-desktop");
    }
    let savedMode = "light";
    let savedPalette = "tailwind-emerald";
    try {
      savedMode = localStorage.getItem("hv_theme_mode") || document.documentElement.dataset.themeMode || "light";
      savedPalette = localStorage.getItem("hv_theme_palette") || document.documentElement.dataset.palette || "tailwind-emerald";
    } catch {
    }
    applyTheme(savedMode, savedPalette, { animate: false, notify: false });

    if (systemDarkQuery && systemDarkQuery.addEventListener) {
      systemDarkQuery.addEventListener("change", () => {
        if (state.themeMode === "system") {
          applyTheme("system", state.themePalette, { animate: true, notify: false });
        }
      });
    }
  }

  function animateValue(el, targetNum, renderFn, duration = 260) {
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

  function retriggerReveal(el) {
    if (!el || REDUCED_MOTION) return;
    el.classList.remove("view-stage");
    void el.offsetWidth;
    el.classList.add("view-stage");
  }

  function computeNetYieldPreview(saleUnit, rentUnit, disc, vac, hold, tx) {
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

  function getSelectedItem() {
    if (!state.overview) return null;
    return state.overview.items.find((x) => x.community.id === state.selectedId) || null;
  }

  function renderSparklineSvg(points) {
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

  function renderTopStatus() {
    const ov = state.overview;
    if (!ov) return;
    updateTitlebarContext();

    const sch = ov.schedule || {};
    const dot = $("scheduleDot");
    const txt = $("schedulePillText");
    const btnSch = $("btnOpenSchedule");
    dot.classList.remove("on", "warn");
    if (sch.installed && sch.state !== "Disabled") {
      dot.classList.add("on");
      txt.textContent = `${sch.schedule_time || "09:30"} 自动`;
      if (btnSch) btnSch.title = `每日 ${sch.schedule_time || "09:30"} 无感自动更新已启用（点击配置）`;
    } else {
      dot.classList.add("warn");
      txt.textContent = "未定时";
      if (btnSch) btnSch.title = "未开启每日定时更新（点击配置）";
    }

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
      $("lastRunSummary").textContent = `最近采集：${r.finished_at || r.started_at}（${r.succeeded}/${r.total_communities}${suffix}）`;
    } else {
      $("lastRunSummary").textContent = "尚未执行采集";
    }
    if (state.viewMode === "settings") {
      renderSettingsHubSummaries();
    }
  }

  function activeSourcesForStrategy(cfg) {
    const st = (cfg && cfg.strategy) || "xingfuli";
    if (DEFAULT_SOURCE_PRIORITY.includes(st)) return [st];
    return Array.from(new Set((cfg && cfg.enabled_sources) || DEFAULT_SOURCE_PRIORITY));
  }

  function updateTopbarSourcePill(cfg, sources, telemetry) {
    const srcDot = $("sourceDot");
    const srcTxt = $("sourcePillText");
    const btnSrc = $("btnOpenSources");
    if (!cfg || !srcDot || !srcTxt) return;

    const st = cfg.strategy || "xingfuli";
    const isSingleSource = DEFAULT_SOURCE_PRIORITY.includes(st);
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
      srcTxt.textContent = isSingleSource ? `${label}·熔断` : `${label}·${openIds.length}源熔断`;
    } else if (loginRequiredIds.length > 0) {
      if (isSingleSource) {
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
      const scopeDesc = isSingleSource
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

  function syncOpenSourceModalHealth(syncState) {
    if (!Array.isArray(syncState.source_alerts)) return;
    state.sourceAlerts = syncState.source_alerts;
    const modalEl = $("sourceModal");
    if (!modalEl || modalEl.classList.contains("hidden")) return;
    const bySrc = syncState.source_health.by_source || {};
    state.sourceCatalog = (state.sourceCatalog || []).map((item) => {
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
      const health = (syncState && syncState.source_health && syncState.source_health.by_source) || {};
      const broken = Object.values(health).filter((h) => h.state === "circuit_open" || h.state === "degraded");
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

  function sortItems(items, mode) {
    const arr = items.slice();
    const num = (v, fb) => (v === null || v === undefined ? fb : Number(v));
    if (mode === "gross_desc") {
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
        if (state.viewMode !== "detail") renderOverviewPanorama();
        updateTitlebarContext();
      });
    });
  }

  function percentile(sortedNums, p) {
    if (!sortedNums.length) return null;
    const idx = (sortedNums.length - 1) * p;
    const lo = Math.floor(idx);
    const hi = Math.ceil(idx);
    if (lo === hi) return sortedNums[lo];
    return sortedNums[lo] + (sortedNums[hi] - sortedNums[lo]) * (idx - lo);
  }

  function buildDailyMacroSeries(items) {
    const byDate = new Map();
    for (const it of items) {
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

  function renderMacroTrendPanel(scopedItems, summary) {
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

    if (tab === "price_12m") {
      const mHist = (state.overview && state.overview.market_price_history) || [];
      if ($("macroTrendTitle")) {
        $("macroTrendTitle").textContent =
          state.selectedDistrict === "ALL"
            ? "近 12 个月官方月度二手房价参考走势"
            : `${state.selectedDistrict} 近 12 个月官方月度二手房价走势`;
      }
      if ($("macroTrendDesc")) {
        $("macroTrendDesc").textContent =
          "外部月度参考口径（房天下查房价官方月度均价，持久存于本地 SQLite），与本地日度租售比快照区分展示";
      }
      renderMarketPrice12mDual(box, mHist, state.selectedDistrict);
      return;
    }

    if (tab === "district_trend") {
      if ($("macroTrendTitle")) $("macroTrendTitle").textContent = "五大核心区域租售比离散区间与中位对比";
      if ($("macroTrendDesc")) $("macroTrendDesc").textContent = "展示各区域最小~最大区间、P25~P75 核心带及毛/净租售比中位锚点，直观识别结构分化";

      const distRows = summary.map((d) => {
        const itemsInD = state.overview.items.filter(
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
      const pad = { top: 24, right: 98, bottom: 26, left: 86 };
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
          return `<g>
            <text x="${pad.left - 10}" y="${(cy + 4).toFixed(1)}" text-anchor="end" fill="var(--ink)" font-size="12" font-weight="600">${escapeHtml(r.district)}</text>
            <line x1="${xOf(r.min).toFixed(1)}" y1="${cy}" x2="${xOf(r.max).toFixed(1)}" y2="${cy}" stroke="var(--ink-muted)" stroke-opacity="0.45" stroke-width="2" />
            <rect x="${xOf(r.p25).toFixed(1)}" y="${(cy - 6).toFixed(1)}" width="${Math.max(4, xOf(r.p75) - xOf(r.p25)).toFixed(1)}" height="12" rx="6" fill="var(--accent)" fill-opacity="0.24" stroke="var(--accent)" stroke-opacity="0.65" stroke-width="1" />
            <circle cx="${xOf(r.net).toFixed(1)}" cy="${cy}" r="4.2" fill="var(--river)" stroke="var(--dot-stroke)" stroke-width="1.5" />
            <circle cx="${xOf(r.gross).toFixed(1)}" cy="${cy}" r="5.2" fill="var(--accent)" stroke="var(--dot-stroke)" stroke-width="1.8" />
            <text x="${W - pad.right + 10}" y="${(cy + 4).toFixed(1)}" fill="var(--accent)" font-size="11.5" font-weight="700">${fmt(r.gross, 2, "%")} <tspan fill="var(--ink-muted)" font-weight="500">(${r.n}项)</tspan></text>
          </g>`;
        })
        .join("");

      box.innerHTML = `<div class="macro-chart-card glass-inset">
        <div class="macro-card-kicker">
          <span>各区域租售比离散箱线（细线=全区间 · 阴影=P25~P75 · 圆点=毛/净中位）</span>
          <span class="macro-card-sub">参照线：2% 国债 · 3.1% 商贷 · 4% 均衡</span>
        </div>
        <svg viewBox="0 0 ${W} ${H}" style="width:100%;height:auto;display:block">
          ${vGrid}
          ${rowsSvg}
        </svg>
      </div>`;
      return;
    }

    if (tab !== "price_trend") return;

    if ($("macroTrendTitle")) $("macroTrendTitle").textContent = "售租单价结构与每日走势";
    if ($("macroTrendDesc")) $("macroTrendDesc").textContent = "左图呈现各区域二手房挂牌单价中位（元/㎡），右图呈现整租单价中位（元/㎡·月）";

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

  const SCOPE_COLORS = {
    "全城": "var(--ink-secondary)",
    "高新区": "var(--accent)",
    "仓山区": "var(--river)",
    "鼓楼区": "#f59e0b",
    "台江区": "#ec4899",
    "晋安区": "#8b5cf6",
  };

  function scopeColor(name, idx = 0) {
    if (SCOPE_COLORS[name]) return SCOPE_COLORS[name];
    const fallback = ["var(--accent)", "var(--river)", "#f59e0b", "#ec4899", "#8b5cf6", "#14b8a6"];
    return fallback[idx % fallback.length];
  }

  function buildMarketPriceSvg(seriesToPlot, W = 540, H = 208) {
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

  function bindMarketHistoryTooltips(containerEl) {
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

  function renderMarketPrice12mDual(box, mHist, focusDist) {
    if (!mHist || !mHist.length) {
      box.innerHTML = `<div class="macro-chart-card glass-inset"><div class="empty-hint">尚未拉取官方近 12 个月月度二手房价参考数据。<button type="button" class="btn btn-glass btn-xs" style="margin-left:8px" id="btnInlineSyncHist">立即拉取 12 个月历史</button></div></div>`;
      const b = $("btnInlineSyncHist");
      if (b) b.addEventListener("click", handleRefreshMarketHistory);
      return;
    }

    const sorted = mHist.slice().sort((a, b) => {
      const ia = MARKET_SCOPE_ORDER.indexOf(a.scope_name);
      const ib = MARKET_SCOPE_ORDER.indexOf(b.scope_name);
      return (ia === -1 ? 99 : ia) - (ib === -1 ? 99 : ib);
    });

    const plotSeries =
      focusDist && focusDist !== "ALL"
        ? sorted.filter((s) => s.scope_name === focusDist)
        : sorted;
    const effPlot = plotSeries.length ? plotSeries : sorted;

    const legendHtml = effPlot
      .map(
        (s, i) =>
          `<span class="mhist-leg-item" data-jump-dist="${s.scope_name === "全城" ? "ALL" : escapeHtml(s.scope_name)}"><i class="mhist-leg-dot" style="background:${scopeColor(s.scope_name, i)}"></i>${escapeHtml(s.scope_name)}</span>`
      )
      .join("");

    box.innerHTML = `<div class="macro-dual-grid">
      <div class="macro-chart-card glass-inset">
        <div class="macro-card-kicker">
          <span>官方月度二手房均价走势（元/㎡）</span>
          <span class="macro-card-sub">${effPlot.length === 1 ? escapeHtml(effPlot[0].source_label || "官方月度参考") : "近 12 个月 · 外部参考口径"}</span>
        </div>
        <div class="mhist-legend">${legendHtml}</div>
        <div class="macro-svg-wrap" id="macroPrice12mSvg">${buildMarketPriceSvg(effPlot, 540, 188)}</div>
      </div>
      <div class="macro-chart-card glass-inset">
        <div class="macro-card-kicker">
          <span>各区域近 12 个月房价累计变动</span>
          <button type="button" class="text-link" id="btnMacroSyncHist" style="font-size:11px">刷新</button>
        </div>
        <div class="mhist-rows">
          ${sorted
            .map((s, i) => {
              const chg = s.change_pct;
              const cls = chg != null && chg >= 0 ? "up" : "dn";
              const chgStr = chg != null ? `${chg >= 0 ? "+" : ""}${chg.toFixed(2)}%` : "—";
              return `<div class="mhist-row" data-jump-dist="${s.scope_name === "全城" ? "ALL" : escapeHtml(s.scope_name)}" title="点击筛选 ${escapeHtml(s.scope_name)}">
                <span class="mhist-scope"><i class="mhist-leg-dot" style="background:${scopeColor(s.scope_name, i)}"></i>${escapeHtml(s.scope_name)}</span>
                <span class="mhist-range tabular">${fmt(s.first_price, 0)} → ${fmt(s.latest_price, 0)}</span>
                <span class="mhist-chg tabular ${cls}">${chgStr}</span>
              </div>`;
            })
            .join("")}
        </div>
      </div>
    </div>`;

    const svgWrap = $("macroPrice12mSvg");
    if (svgWrap) bindMarketHistoryTooltips(svgWrap);
    const refBtn = $("btnMacroSyncHist");
    if (refBtn) refBtn.addEventListener("click", handleRefreshMarketHistory);
    box.querySelectorAll("[data-jump-dist]").forEach((el) => {
      el.addEventListener("click", () => {
        const d = el.dataset.jumpDist;
        state.selectedDistrict = d === "ALL" || state.selectedDistrict === d ? "ALL" : d;
        renderDistrictChips();
        renderSidebar();
        renderOverviewPanorama();
      });
    });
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
    renderDistrictComparisonPanel(ov, summary, maxYield);
    renderLeaderboardPanel(scopedItems, distFilter);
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
        el.addEventListener("click", () => {
          const d = el.dataset.jumpDist;
          state.selectedDistrict = state.selectedDistrict === d ? "ALL" : d;
          renderDistrictChips();
          renderSidebar();
          renderOverviewPanorama();
        });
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
                  <div class="top-track-sub top-track-sub-row"><span>${escapeHtml(c.district || c.city)} · 售 ${fmt(s.sale_unit_median, 0)} / 租 ${fmt(s.rent_unit_median, 1)}</span>${renderSnapshotSourceBadges(s, true)}</div>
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

  function renderDistrictComparisonPanel(ov, summary, maxYield) {
    $("districtBarsBox").innerHTML = summary.length
      ? summary
          .map((d) => {
            const g = Number(d.median_gross_yield_pct || 0);
            const n = Number(d.median_net_yield_pct || 0);
            const gw = Math.min(100, (g / maxYield) * 100).toFixed(1);
            const nw = Math.min(100, (n / maxYield) * 100).toFixed(1);
            return `<div class="dbar-row">
              <div class="dbar-label" data-jump-dist="${escapeHtml(d.district)}" title="点击筛选该区域">${escapeHtml(d.district)} <span style="font-weight:400;color:var(--ink-muted)">(${d.distinct_projects}盘)</span></div>
              <div class="dbar-tracks">
                <div class="dbar-track"><div class="dbar-fill-gross" data-target-w="${gw}" style="width:${REDUCED_MOTION ? gw : 0}%"></div></div>
                <div class="dbar-track"><div class="dbar-fill-net" data-target-w="${nw}" style="width:${REDUCED_MOTION ? nw : 0}%"></div></div>
              </div>
              <div class="dbar-nums tabular">
                <div style="color:var(--accent);font-weight:700">毛 ${fmt(d.median_gross_yield_pct, 2, "%")}</div>
                <div style="color:var(--river);font-weight:600">净 ${fmt(d.median_net_yield_pct, 2, "%")}</div>
              </div>
            </div>`;
          })
          .join("")
      : '<div class="empty-hint">暂无区域汇总数据</div>';

    if (!REDUCED_MOTION) {
      requestAnimationFrame(() => {
        $("districtBarsBox")
          .querySelectorAll("[data-target-w]")
          .forEach((bar) => {
            bar.style.width = `${bar.dataset.targetW}%`;
          });
      });
    }

    $("districtBarsBox").querySelectorAll("[data-jump-dist]").forEach((el) => {
      el.addEventListener("click", () => {
        const d = el.dataset.jumpDist;
        state.selectedDistrict = state.selectedDistrict === d ? "ALL" : d;
        renderDistrictChips();
        renderSidebar();
        renderOverviewPanorama();
      });
    });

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
    $("districtSummaryTbody").querySelectorAll("[data-expand-dist]").forEach((btn) => {
      btn.addEventListener("click", () => openAddModal("expand", btn.dataset.expandDist, true));
    });
    $("districtSummaryTbody").querySelectorAll("[data-sync-dist]").forEach((btn) => {
      btn.addEventListener("click", () => triggerDistrictSync(btn.dataset.syncDist));
    });
  }

  function renderLeaderboardPanel(scopedItems, distFilter) {
    const q = ($("sidebarFilter").value || "").trim().toLowerCase();
    const filtered = scopedItems.filter((it) => {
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
        ? `全部监控楼盘租售比排行榜（${ranked.length} 项）`
        : `${distFilter} 监控楼盘租售比排行榜（${ranked.length} 项）`;

    $("leaderboardTbody").innerHTML = ranked
      .map((it, idx) => {
        const c = it.community;
        const s = it.latest || {};
        const ratio = s.price_to_monthly_rent ? `1:${Math.round(s.price_to_monthly_rent)}` : "—";
        const samples = s.sale_count_valid != null ? `${s.sale_count_valid} / ${s.rent_count_valid}` : "未采集";
        const srcHtml = renderSnapshotSourceBadges(s, true) || '<span style="color:var(--ink-muted)">—</span>';
        return `<tr class="lb-row" data-cid="${c.id}">
          <td class="num-col" style="color:var(--ink-muted)">${idx + 1}</td>
          <td><span class="tag-pill tag-muted">${escapeHtml(c.district || c.city)}</span></td>
          <td><strong>${escapeHtml(c.display_name)}</strong></td>
          <td>${srcHtml}</td>
          <td class="num-col" style="color:var(--accent);font-weight:700">${fmt(s.annual_yield_pct, 2, "%")}</td>
          <td class="num-col" style="color:var(--river);font-weight:600">${fmt(s.net_annual_yield_pct, 2, "%")}</td>
          <td class="num-col">${ratio}</td>
          <td class="num-col">${fmt(s.sale_unit_median, 0, " 元/㎡")}</td>
          <td class="num-col">${fmt(s.rent_unit_median, 2, " 元/㎡·月")}</td>
          <td class="num-col">${samples}</td>
        </tr>`;
      })
      .join("");

    $("leaderboardTbody").querySelectorAll(".lb-row").forEach((tr) => {
      tr.addEventListener("click", () => selectCommunity(Number(tr.dataset.cid)));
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
    if (state.detailTab === "netlab") renderNetWaterfall();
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
    if ($("settingsContent")) $("settingsContent").classList.toggle("hidden", mode !== "settings");

    if (mode === "detail") {
      renderDetailHeaderAndMetrics();
      applyDetailSubTab(state.detailTab);
      if (animate) retriggerReveal($("detailContent"));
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
        const y = s && s.annual_yield_pct !== null ? fmt(s.annual_yield_pct, 2, "%") : "未采集";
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
        const priceLine =
          s && s.sale_unit_median
            ? `售 ${fmt(s.sale_unit_median, 0)} / 租 ${fmt(s.rent_unit_median, 1)}`
            : "点击后可立即采集";

        const srcBadges = renderSnapshotSourceBadges(s, true);

        return `<button type="button" class="watch-item ${active} ${paused}" data-cid="${c.id}">
          <div class="watch-top">
            <span class="watch-name">${escapeHtml(c.display_name)}</span>
            <span class="watch-yield tabular ${yCls}">${y}</span>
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
        </button>`;
      })
      .join("");

    container.querySelectorAll(".watch-item").forEach((btn) => {
      btn.addEventListener("click", () => selectCommunity(Number(btn.dataset.cid)));
    });
  }

  function renderDelta(elId, val, unit) {
    const el = $(elId);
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

  function renderRuler(grossYield, netYield, ratioN) {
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
      verdict.textContent = "待采集数据后自动定位收益率区间";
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

  function renderNetWaterfall() {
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
  }

  function renderTrendChart() {
    const box = $("trendChartBox");
    const metric = state.trendMetric;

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

    if ($("trendSubtitle")) {
      $("trendSubtitle").textContent = "按日沉淀本地真实快照，持续观察毛/净租售比与挂牌价变动";
    }
    const rows = (state.selectedHistory || []).filter(
      (h) => h[metric] !== null && h[metric] !== undefined
    );

    if (!rows.length) {
      box.innerHTML = '<div class="empty-hint">暂无历史快照数据，点击上方「采集此小区」立即获取今日数据。</div>';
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

  function renderScatterChart(listings, type) {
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
    let minX = Math.min(...xs), maxX = Math.max(...xs);
    let minY = Math.min(...ys), maxY = Math.max(...ys);
    if (minX === maxX) { minX -= 5; maxX += 5; }
    if (minY === maxY) { minY *= 0.9; maxY *= 1.1; }
    const padX = (maxX - minX) * 0.08;
    const padY = (maxY - minY) * 0.14;
    minX -= padX; maxX += padX; minY -= padY; maxY += padY;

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
      const cid = canonicalSourceId(r.source || (type === "sale" ? "fang_esf" : "fang_zu"));
      srcCounts.set(cid, (srcCounts.get(cid) || 0) + 1);
    });
    const srcSummary = Array.from(srcCounts.entries())
      .map(([cid, cnt]) => `<span class="source-badge src-${escapeHtml(cid)} source-badge-xs">${escapeHtml(SOURCE_LABELS[cid] || cid)} ${cnt}</span>`)
      .join("");
    const unitLbl = type === "sale" ? "挂牌单价 (元/㎡) vs 面积 (㎡)" : "单位月租 (元/㎡·月) vs 面积 (㎡)";
    box.innerHTML = `<div style="display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:6px;font-size:11.5px;color:var(--ink-secondary);margin-bottom:4px">
      <span class="top-track-sub-row"><span>${unitLbl}</span>${srcSummary ? `<span class="source-badge-group">${srcSummary}</span>` : ""}</span>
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
        const dotSrc = renderSourceBadge(r.source || (type === "sale" ? "fang_esf" : "fang_zu"), true);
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

  function normalizeListingUrl(raw) {
    if (!raw) return "";
    return String(raw).replace(
      /^https:\/\/m\.xflapp\.com\/([a-z0-9-]+)\/ershoufang\/([^/?#]+?)(?:\.html)?$/i,
      "https://m.xflapp.com/ershoufang/$1-$2.html"
    );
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

    if (tab === "sale") {
      thead.innerHTML = `<tr>
        <th>房源标题（点击查看原页）</th>
        <th>标注小区</th>
        <th>来源</th>
        <th>户型</th>
        <th class="num-col">面积</th>
        <th class="num-col">总价</th>
        <th class="num-col">单价</th>
        <th>状态</th>
      </tr>`;
    } else {
      thead.innerHTML = `<tr>
        <th>房源标题（点击查看原页）</th>
        <th>标注小区</th>
        <th>来源</th>
        <th>方式 / 户型</th>
        <th class="num-col">面积</th>
        <th class="num-col">月租金</th>
        <th class="num-col">单位月租</th>
        <th>状态</th>
      </tr>`;
    }

    if (!filtered.length) {
      tbody.innerHTML = `<tr><td colspan="8" class="empty-hint">暂无${tab === "sale" ? "在售二手房" : "整租房源"}样本</td></tr>`;
      return;
    }

    tbody.innerHTML = filtered
      .map((r) => {
        const trCls = r.excluded_reason ? "row-excluded" : r.is_outlier ? "row-outlier" : "";
        let badge = '<span class="tag-pill tag-ok">参与统计</span>';
        if (r.excluded_reason) {
          badge = `<span class="tag-pill tag-muted">${escapeHtml(EXCLUDED_LABELS[r.excluded_reason] || r.excluded_reason)}</span>`;
        } else if (r.is_outlier) {
          badge = '<span class="tag-pill tag-warn">IQR 异常值</span>';
        }
        const listingUrl = normalizeListingUrl(r.url);
        const titleCell = listingUrl
          ? `<a class="listing-link" href="${escapeHtml(listingUrl)}" target="_blank" rel="noopener noreferrer" title="${escapeHtml(r.title)}">${escapeHtml(r.title || r.source_listing_id)}</a>`
          : escapeHtml(r.title || r.source_listing_id);
        const srcBadge = renderSourceBadge(r.source || (tab === "sale" ? "fang_esf" : "fang_zu"));

        if (tab === "sale") {
          return `<tr class="${trCls}">
            <td>${titleCell}</td>
            <td>${escapeHtml(r.community_label || "—")}</td>
            <td>${srcBadge}</td>
            <td>${escapeHtml(r.rooms || "—")}</td>
            <td class="num-col">${fmt(r.area_sqm, 1, "㎡")}</td>
            <td class="num-col">${fmt(r.total_price_wan, 1, "万")}</td>
            <td class="num-col"><strong>${fmt(r.unit_price_sqm, 0, "元/㎡")}</strong></td>
            <td>${badge}</td>
          </tr>`;
        }
        return `<tr class="${trCls}">
          <td>${titleCell}</td>
          <td>${escapeHtml(r.community_label || "—")}</td>
          <td>${srcBadge}</td>
          <td>${escapeHtml([r.rent_mode, r.rooms].filter(Boolean).join(" · ") || "—")}</td>
          <td class="num-col">${fmt(r.area_sqm, 1, "㎡")}</td>
          <td class="num-col">${fmt(r.monthly_rent, 0, "元/月")}</td>
          <td class="num-col"><strong>${fmt(r.rent_per_sqm_month, 2, "元/㎡·月")}</strong></td>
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
    const strategyName = STRATEGY_LABELS[meta.source_strategy] || (c.source_preference ? STRATEGY_LABELS[c.source_preference] : "房天下");
    const saleSrcTxt = sf.source_label || "房天下";
    const rentSrcTxt = rf.source_label || "房天下";
    const bmSrcLabel = SOURCE_LABELS[bm.source] || "房天下";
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
      ["物业费 / 交易热度", [bm.property_fee, bm.heat_level ? "热度:" + bm.heat_level : ""].filter(Boolean).join(" · ") || "—"],
      ["小区地址", bm.address || lj.region || "—"],
    ];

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
                  const sid = a.source || "fang";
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
          ([k, v]) => `<div class="bm-card"><div class="bm-k">${escapeHtml(k)}</div><div class="bm-v tabular">${escapeHtml(v)}</div></div>`
        )
        .join("") +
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
      const saleSrcBadges = renderSourceListBadges(srcInfo.sale, { compact: true, maxShow: 3 });
      const rentSrcBadges = renderSourceListBadges(srcInfo.rent, { compact: true, maxShow: 3 });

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
    updateTitlebarContext();
  }

  async function selectCommunity(cid) {
    const modeChanged = state.viewMode !== "detail";
    state.viewMode = "detail";
    state.selectedId = cid;
    renderSidebar();
    applyViewMode(modeChanged);

    try {
      const [histRes, listRes] = await Promise.all([
        api(`/api/communities/${cid}/history?days=90`),
        api(`/api/communities/${cid}/listings?include_excluded=${state.includeExcluded ? 1 : 0}`),
      ]);
      state.selectedHistory = histRes.history || [];
      state.selectedListings = listRes.listings || [];
      renderTrendChart();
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

    updateSyncBanner(ov.sync_state);
  }

  function updateSyncBanner(syncState) {
    const banner = $("syncBanner");
    const running = Boolean(syncState && syncState.running);
    banner.classList.toggle("hidden", !running);
    $("btnSyncAll").disabled = running;
    $("btnSyncOne").disabled = running;
    if (running) {
      $("syncBannerText").textContent = syncState.phase || syncState.message || "正在分平台串行采集公开房源数据…";
      renderSyncPlatformProgress(syncState);
      startSyncPolling();
    } else if (syncState) {
      renderSyncPlatformProgress(syncState);
    }
  }

  function startSyncPolling() {
    if (state.syncPollTimer) return;
    let lastSavedCount = 0;
    state.syncPollTimer = setInterval(async () => {
      try {
        const st = await api("/api/sync/status");
        if (!st.running) {
          clearInterval(state.syncPollTimer);
          state.syncPollTimer = null;
          $("syncBanner").classList.add("hidden");
          $("btnSyncAll").disabled = false;
          $("btnSyncOne").disabled = false;
          renderSyncPlatformProgress(st);
          await refreshOverview(true);
          if (st.last_error) showToast(`采集出现异常：${st.last_error}`);
          else showToast("今日房源与毛/净租售比数据已更新");
        } else {
          $("syncBannerText").textContent = st.phase || st.message || "正在分平台串行采集公开房源数据…";
          renderSyncPlatformProgress(st);
          const curSaved = Number(st.saved_count || 0);
          if (curSaved > lastSavedCount) {
            lastSavedCount = curSaved;
            const hasOpenModal = Boolean(document.querySelector(".modal-backdrop:not(.hidden)"));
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

  function openModal(id) {
    const el = $(id);
    if (!el) return;
    el.classList.remove("hidden");
    const body = el.querySelector(".modal-body");
    if (body) body.scrollTop = 0;
  }

  function closeModal(id) {
    $(id).classList.add("hidden");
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
              <div class="cand-name">${escapeHtml(c.name)} ${renderSourceBadge(c.source || "fang")}</div>
              <div class="cand-meta">${escapeHtml([c.district, c.bizcircle, c.property_type, c.build_year ? c.build_year + "年" : "", c.esf_hint].filter(Boolean).join(" · "))}</div>
            </div>
            <div class="cand-price tabular">${c.benchmark_price_sqm ? fmt(c.benchmark_price_sqm, 0, "元/㎡") : "点击填入"}</div>
          </button>`
          )
          .join("");

      box.querySelectorAll("button.cand-item").forEach((btn) => {
        btn.addEventListener("click", () => {
          const c = cands[Number(btn.dataset.cidx)];
          $("fDisplayName").value = c.name;
          $("fDistrict").value = c.district || "";
          $("fSearchKeyword").value = c.matched_query || c.name;
          $("fMatchKeywords").value = c.name;
          $("fNewcode").value = c.fang_newcode || "";
          showToast(`已填入「${c.name}」（来源：${c.source_label || SOURCE_LABELS[c.source] || "房天下"}）`);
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
        search_keyword: c.name,
        fang_newcode: c.fang_newcode || "",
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
      resBox.innerHTML = `<strong>导入完成：</strong>成功新增 <strong>${res.added_count}</strong> 个，跳过重复 ${res.skipped_count} 个${res.failed_count ? `，失败 ${res.failed_count} 个` : ""}。当前共监控 ${res.total_watchlist} 项。` +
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

      const runStatusLabel = (st) => {
        if (st === "ok") return "完成";
        if (st === "partial") return "部分完成";
        if (st === "running") return "进行中";
        if (st === "interrupted") return "已中断";
        if (st === "failed") return "失败";
        return st || "未知";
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

  function beikeVerificationPage(source) {
    const t = source?.telemetry;
    if (source?.id !== "beike" || !["circuit_open", "half_open"].includes(t?.state)) return "";
    if (typeof t.verification_page !== "string") return "";
    try {
      const url = new URL(t.verification_page);
      if (url.protocol !== "https:" || url.port || url.href !== url.origin + url.pathname) return "";
      const saleOrCommunity = /^[a-z0-9-]+\.ke\.com$/.test(url.hostname) && /^\/(ershoufang|xiaoqu)\//.test(url.pathname);
      const rent = /^[a-z0-9-]+\.zu\.ke\.com$/.test(url.hostname) && url.pathname.startsWith("/zufang/");
      return saleOrCommunity || rent ? url.href : "";
    } catch {
      return "";
    }
  }

  function beikeVerificationAction(page, includeAppCheck = false) {
    if (!page) return "";
    const button = includeAppCheck
      ? '<button type="button" class="btn btn-glass btn-xs" data-beike-access="last_blocked">用应用验证此页</button>'
      : "";
    return `<div class="beike-verification"><a class="listing-link btn btn-ghost btn-xs" href="${escapeHtml(page)}" target="_blank" rel="noopener noreferrer">打开贝壳原页验证 ↗</a> ${button} 如页面要求，请在外部浏览器完成验证。冷却结束后可在应用中复测。</div>`;
  }

  function beikeCheckMessage(res) {
    const session = res.session_mode === "configured" ? "应用已配置登录 Cookie"
      : res.session_mode === "guest" ? "应用未配置登录 Cookie" : "";
    const outcome = res.message || (res.attempted && (res.ok ? `读取到 ${res.fetched_count} 条挂牌` : "访问失败"));
    return [session, res.attempted === false && "已跳过请求", outcome].filter(Boolean).join(" · ");
  }

  function renderBeikeAccessCheck() {
    const isBeike = $("cookieSourceSelect")?.value === "beike";
    const meta = state.sourceCatalog.find((s) => s.id === "beike");
    const page = beikeVerificationPage(meta);
    const check = state.beikeAccessCheck;
    if (!isBeike && check?.origin === "editor") check.origin = null;

    const editorBtn = $("btnBeikeAccess");
    if (editorBtn) {
      editorBtn.classList.toggle("hidden", !isBeike);
      editorBtn.dataset.beikeAccess = page ? "last_blocked" : "rent";
      editorBtn.textContent = page ? "用应用验证此页" : "测试整租访问";
    }
    document.querySelectorAll("button[data-beike-access]").forEach((button) => {
      button.disabled = Boolean(check?.pending || state.cookieTestSource);
    });
    for (const [origin, id] of [["card", "beikeCardAccessResult"], ["editor", "beikeEditorAccessResult"]]) {
      const result = $(id);
      if (!result) continue;
      if (check?.origin !== origin) {
        result.className = "cookie-result hidden";
        result.textContent = "";
        continue;
      }
      result.className = `cookie-result ${check.pending ? "" : check.ok ? "is-ok" : "is-err"}`;
      result.textContent = check.message;
      if (origin === "editor" && check.page && check.page === page) {
        result.insertAdjacentHTML("beforeend", beikeVerificationAction(page));
      }
    }
  }

  async function verifyBeikeAccess(target, origin) {
    if (state.beikeAccessCheck?.pending || state.cookieTestSource) return;
    if (origin === "editor" && $("cookieSourceSelect")?.value !== "beike") return;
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
    state.beikeAccessCheck = check;
    if (origin === "editor" && $("cookieTestResult")) {
      $("cookieTestResult").className = "cookie-result hidden";
      $("cookieTestResult").textContent = "";
    }
    syncCookieEditorPanel();
    try {
      const res = await api("/api/sources/beike/verify", { method: "POST", body: JSON.stringify(request) });
      if (state.beikeAccessCheck !== check) return;
      check.ok = res.attempted === true && res.ok;
      check.message = `${label} · ${beikeCheckMessage(res)}`;
      const st = res.source_status;
      if (st) {
        state.sourceCatalog = st.sources || state.sourceCatalog;
        state.sourceAlerts = st.alerts || state.sourceAlerts;
        if (res.status === "needs_verification") {
          check.page = beikeVerificationPage(st.sources?.find((s) => s.id === "beike"));
        }
        renderSourceModalState();
        updateTopbarSourcePill(st.config, st.sources, st.telemetry);
      }
    } catch (err) {
      check.ok = false;
      check.message = `${label} · ${err.message}`;
    } finally {
      check.pending = false;
      syncCookieEditorPanel();
    }
  }

  function renderSourceModalState() {
    const draft = state.sourceDraft;
    if (!draft) return;

    document.querySelectorAll("#sourceStrategyGrid .strategy-card").forEach((card) => {
      const active = card.dataset.strategy === draft.strategy;
      card.classList.toggle("active", active);
      card.setAttribute("aria-checked", String(active));
    });

    if ($("srcMinSamples")) {
      $("srcMinSamples").value = String(draft.min_samples_before_fallback ?? 3);
    }

    const catalogById = new Map((state.sourceCatalog || []).map((s) => [s.id, s]));
    const box = $("sourceListBox");
    if (!box) return;

    const prio = draft.priority || DEFAULT_SOURCE_PRIORITY;
    const enabledSet = new Set(draft.enabled_sources || []);

    box.innerHTML = prio
      .map((id, idx) => {
        const meta = catalogById.get(id) || {
          id,
          name: SOURCE_LABELS[id] || id,
          tier: id === "beike" || id === "xingfuli" ? "core" : "supplement",
          channels: [],
          city_count: 0,
          health: "ready",
          health_note: "",
          description: "",
          cookie_supported: false,
          cookie_required: false,
          cookie_configured: false,
        };
        const isCore = meta.tier === "core" || id === "beike" || id === "xingfuli";
        const tierPill = isCore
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
              ${renderSourceBadge(id)}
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
      const alerts = state.sourceAlerts || [];
      if (!alerts.length) {
        alertsBox.innerHTML = '<div class="empty-hint" style="padding:4px 0">暂无实时告警，各数据源运行平稳（跨进程定时任务告警亦会自动同步至此）。</div>';
      } else {
        alertsBox.innerHTML = `<div class="source-alerts-title">实时与历史数据源健康事件（最新 ${alerts.length} 条）</div>` +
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
        const next = new Set(state.sourceDraft.enabled_sources || []);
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
        state.sourceDraft.enabled_sources = Array.from(next);
        renderSourceModalState();
      });
    });

    box.querySelectorAll(".src-move-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        const sid = btn.dataset.srcId;
        const dir = Number(btn.dataset.dir);
        const list = (state.sourceDraft.priority || []).slice();
        const i = list.indexOf(sid);
        const j = i + dir;
        if (i < 0 || j < 0 || j >= list.length) return;
        [list[i], list[j]] = [list[j], list[i]];
        state.sourceDraft.priority = list;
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
        if (inp) inp.focus();
      });
    });

    syncCookieEditorPanel();
  }

  function syncCookieEditorPanel() {
    const sel = $("cookieSourceSelect");
    if (!sel) return;
    const sid = sel.value || "beike";
    const meta = (state.sourceCatalog || []).find((s) => s.id === sid);
    const pill = $("cookieStatusPill");
    const prev = $("cookiePreviewText");
    const clearBtn = $("btnClearCookie");
    const testBtn = $("btnTestCookie");
    const help = $("cookieHelpText");
    const guide = $("beikeCookieGuide");
    const input = $("cookieInput");
    const result = $("cookieTestResult");
    if (result?.dataset.testSource && result.dataset.testSource !== sid) {
      result.className = "cookie-result hidden";
      result.textContent = "";
      delete result.dataset.testSource;
    }
    const action = result?.querySelector(".beike-verification");
    if (action && action.querySelector("a").getAttribute("href") !== beikeVerificationPage(meta)) {
      action.remove();
    }
    if (guide) guide.classList.toggle("hidden", sid !== "beike");
    if (input) {
      input.placeholder = sid === "beike"
        ? "例如 name=value; another=value"
        : "在浏览器登录官网后按 F12 → Network → 任选该站点请求 → 复制 Request Headers 中的 Cookie 值粘贴至此…";
    }
    const needsLogin = meta && (meta.health === "needs_cookie" || meta.cookie_required);
    if (testBtn) {
      testBtn.disabled = Boolean(state.cookieTestSource || (sid === "beike" && state.beikeAccessCheck?.pending));
      testBtn.textContent = state.cookieTestSource ? "验证中…" : sid === "beike" ? "测试二手房访问" : "验证当前 Cookie";
    }
    if (help) {
      help.textContent = sid === "beike"
        ? "遇到验证码或限流时，按面板显示的冷却时间等待后再测试。"
        : "Cookie 保存在本机 data/home_viewer.db。站点要求重新登录时，请更新已保存的 Cookie。";
    }
    if (pill) {
      if (meta && meta.cookie_configured) {
        if (meta.health === "needs_cookie") {
          pill.className = "tag-pill tag-warn";
          pill.textContent = "已配置 · 可能过期";
        } else {
          pill.className = "tag-pill tag-ok";
          pill.textContent = "已配置本机 Cookie";
        }
      } else if (needsLogin) {
        pill.className = "tag-pill tag-warn";
        pill.textContent = "未配置 · 需要登录";
      } else {
        pill.className = "tag-pill tag-muted";
        pill.textContent = "未配置（匿名）";
      }
    }
    if (prev) {
      prev.textContent =
        meta && meta.cookie_configured
          ? `已保存摘要：${meta.cookie_preview || "***"}（${meta.cookie_len || 0} 字符）`
          : needsLogin
          ? "请在官网登录后配置本人的 Cookie"
          : sid === "beike"
          ? "可直接测试公开房源页面"
          : "当前使用公开匿名访问。粘贴登录后 Cookie 可提升批量配额";
    }
    if (clearBtn) {
      clearBtn.disabled = !(meta && meta.cookie_configured);
    }
    renderBeikeAccessCheck();
  }

  async function handleSaveCookie() {
    const sid = (($("cookieSourceSelect") && $("cookieSourceSelect").value) || "beike").trim();
    const raw = (($("cookieInput") && $("cookieInput").value) || "").trim();
    if (!raw) {
      showToast("请先粘贴从浏览器复制的 Cookie 字符串");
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
      state.sourceCatalog = st.sources || [];
      state.sourceAlerts = st.alerts || [];
      if ($("cookieInput")) $("cookieInput").value = "";
      renderSourceModalState();
      updateTopbarSourcePill(st.config, st.sources, st.telemetry);
      if (resEl) {
        resEl.className = "cookie-result is-ok";
        resEl.textContent = `已保存 ${SOURCE_LABELS[sid] || sid} Cookie，可点击「${sid === "beike" ? "测试二手房访问" : "验证当前 Cookie"}」测试连通性。`;
      }
      showToast(`已保存 ${SOURCE_LABELS[sid] || sid} 本机 Cookie`);
    } catch (err) {
      if (resEl) {
        resEl.className = "cookie-result is-err";
        resEl.textContent = `保存 Cookie 失败：${err.message}`;
      }
      showToast(`保存失败：${err.message}`);
    } finally {
      btn.disabled = false;
      btn.textContent = "保存 Cookie";
    }
  }

  async function handleClearCookie() {
    const sid = (($("cookieSourceSelect") && $("cookieSourceSelect").value) || "beike").trim();
    const btn = $("btnClearCookie");
    const resEl = $("cookieTestResult");
    btn.disabled = true;
    try {
      const st = await api("/api/sources/cookies", {
        method: "POST",
        body: JSON.stringify({ source_id: sid, cookie: "" }),
      });
      state.sourceCatalog = st.sources || [];
      state.sourceAlerts = st.alerts || [];
      if ($("cookieInput")) $("cookieInput").value = "";
      renderSourceModalState();
      updateTopbarSourcePill(st.config, st.sources, st.telemetry);
      if (resEl) {
        resEl.className = "cookie-result";
        resEl.textContent = `已清除 ${SOURCE_LABELS[sid] || sid} 的本机 Cookie。`;
      }
      showToast(`已清除 ${SOURCE_LABELS[sid] || sid} Cookie`);
    } catch (err) {
      showToast(`清除失败：${err.message}`);
    } finally {
      syncCookieEditorPanel();
    }
  }

  async function handleTestCookie() {
    const sid = (($("cookieSourceSelect") && $("cookieSourceSelect").value) || "beike").trim();
    if (state.cookieTestSource || (sid === "beike" && state.beikeAccessCheck?.pending)) return;
    state.cookieTestSource = sid;
    if (state.beikeAccessCheck?.origin === "editor") state.beikeAccessCheck.origin = null;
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
        state.sourceCatalog = res.source_status.sources || state.sourceCatalog;
        state.sourceAlerts = res.source_status.alerts || state.sourceAlerts;
        renderSourceModalState();
        updateTopbarSourcePill(
          res.source_status.config,
          res.source_status.sources,
          res.source_status.telemetry
        );
      }
      const beike = sid === "beike";
      const ok = res.ok && (!beike || res.attempted === true);
      if (resEl?.dataset.testSource === sid) {
        resEl.className = `cookie-result ${ok ? "is-ok" : "is-err"}`;
        resEl.textContent = beike ? beikeCheckMessage(res) : res.message || (ok ? "验证通过" : "验证未通过");
        if (beike && res.source_id === sid && res.attempted === true && !ok && res.status === "blocked") {
          const source = res.source_status?.sources?.find((s) => s.id === sid);
          const page = beikeVerificationPage(source);
          if (page) resEl.insertAdjacentHTML("beforeend", beikeVerificationAction(page));
        }
      }
      const outcome = beike && res.attempted === false ? "已跳过请求"
        : beike && res.status === "empty" && ok ? "页面显示无匹配房源"
        : ok ? "验证通过" : "验证未通过";
      showToast(`${SOURCE_LABELS[sid] || sid} ${outcome}`);
    } catch (err) {
      if (resEl?.dataset.testSource === sid) {
        resEl.className = "cookie-result is-err";
        resEl.textContent = `验证请求异常：${err.message}`;
      }
      showToast(`验证失败：${err.message}`);
    } finally {
      state.cookieTestSource = "";
      btn.disabled = false;
      syncCookieEditorPanel();
    }
  }

  function handleOpenCookieLogin() {
    const sid = (($("cookieSourceSelect") && $("cookieSourceSelect").value) || "beike").trim();
    const meta = (state.sourceCatalog || []).find((s) => s.id === sid);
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

  const UPDATE_STATE_LABELS = {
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

  function isUpdateAvailableState(st) {
    if (!st) return false;
    const hasNew = Boolean(st.latest_version && st.latest_version !== st.current_version);
    return (
      ["available", "unsupported", "downloading", "downloaded", "installing", "restarting"].includes(
        st.state
      ) ||
      (st.state === "error" && hasNew)
    );
  }

  function updateSettingsIndicators() {
    const showDot = isUpdateAvailableState(state.updateStatus);
    if ($("settingsUpdateDot")) $("settingsUpdateDot").classList.toggle("hidden", !showDot);
    if ($("footUpdateDot")) $("footUpdateDot").classList.toggle("hidden", !showDot);
    const btn = $("btnOpenSettings");
    if (btn) {
      const latest = state.updateStatus && state.updateStatus.latest_version;
      btn.title = showDot && latest
        ? `设置 · 发现新版本 v${latest} (Ctrl+,)`
        : "设置与版本检查更新 (Ctrl+,)";
    }
  }

  function syncSettingsAppearanceUI() {
    const mode = state.themeMode || "light";
    const resolved = resolveThemeMode(mode);
    document.querySelectorAll("#settingsThemeModeList .settings-radio-row").forEach((row) => {
      const active = row.dataset.setTmode === mode;
      row.classList.toggle("is-selected", active);
      row.setAttribute("aria-checked", String(active));
    });
    if ($("settingsResolvedThemeText")) {
      const pal = findPalette(state.themePalette);
      $("settingsResolvedThemeText").textContent = `当前实际使用：${resolved === "dark" ? "深色主题" : "浅色主题"} · ${pal.name}`;
    }
    const chipsBox = $("settingsPaletteChips");
    if (chipsBox) {
      chipsBox.innerHTML = THEME_PALETTES.map((p) => {
        const sw = resolved === "dark" ? p.darkSwatches : p.lightSwatches;
        const active = p.id === state.themePalette;
        return `<button type="button" class="settings-pal-chip ${active ? "is-selected" : ""}" role="radio" aria-checked="${active}" data-set-pal="${p.id}">
          <span class="pal-dots" aria-hidden="true"><i style="background:${sw[0]}"></i><i style="background:${sw[1]}"></i></span>
          <span>${escapeHtml(p.short)}</span>
        </button>`;
      }).join("");
      chipsBox.querySelectorAll("[data-set-pal]").forEach((btn) => {
        btn.addEventListener("click", () => {
          applyTheme(state.themeMode, btn.dataset.setPal, { animate: true, notify: true });
        });
      });
    }
  }

  function renderSettingsHubSummaries() {
    const ov = state.overview;
    if ($("setSrcSummary") && ov && ov.source_status && ov.source_status.config) {
      const cfg = ov.source_status.config;
      const st = cfg.strategy || "xingfuli";
      const stLabel = STRATEGY_LABELS[st] || st;
      const sources = ov.source_status.sources || [];
      if (DEFAULT_SOURCE_PRIORITY.includes(st)) {
        const cur = sources.find((x) => x.id === st);
        const curStatus = cur && cur.health === "needs_cookie"
          ? `${stLabel}需要登录`
          : cur && cur.health === "circuit_open"
          ? `${stLabel}冷却熔断中`
          : cur && cur.cookie_configured
          ? `${stLabel}已配置 Cookie`
          : `${stLabel}使用公开访问`;
        $("setSrcSummary").textContent = `当前策略：仅${stLabel} · ${curStatus}`;
      } else {
        const prioTxt = (cfg.priority || []).slice(0, 3).map((id) => SOURCE_LABELS[id] || id).join(" → ");
        const enabledSet = new Set(cfg.enabled_sources || []);
        const bk = enabledSet.has("beike") ? sources.find((x) => x.id === "beike") : null;
        const bkPart = !bk
          ? ""
          : bk.health === "needs_cookie"
          ? " · 贝壳需要登录"
          : bk.cookie_configured
          ? " · 贝壳 Cookie 已配置"
          : " · 贝壳使用公开访问";
        $("setSrcSummary").textContent = `当前策略：${stLabel} · 优先 ${prioTxt}${bkPart}`;
      }
    }
    if ($("setSchSummary") && ov && ov.schedule) {
      const sch = ov.schedule;
      $("setSchSummary").textContent =
        sch.installed && sch.state !== "Disabled"
          ? `每日 ${sch.schedule_time || "09:30"} 无感自动采集已启用（上次：${sch.last_run_time || "—"}）`
          : "尚未安装 Windows 每日定时计划任务（点击一键启用）";
    }
  }

  function renderAppUpdateCard() {
    updateSettingsIndicators();
    const st = state.updateStatus;
    const op = state.updateOperation;
    const curVer = (st && st.current_version) || "0.2.1";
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

  function renderSettingsView() {
    syncSettingsAppearanceUI();
    renderSettingsHubSummaries();
    renderAppUpdateCard();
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

  async function openSourceModal() {
    openModal("sourceModal");
    loadCityDatalist();
    const item = getSelectedItem();
    if (item && item.community) {
      if ($("probeCity")) $("probeCity").value = item.community.city || "福州";
      if ($("probeKeyword")) $("probeKeyword").value = item.community.search_keyword || item.community.display_name || "中海寰宇";
    }
    try {
      const st = await api("/api/sources");
      state.sourceCatalog = st.sources || [];
      state.sourceAlerts = st.alerts || (st.telemetry && st.telemetry.alerts) || [];
      state.sourceDraft = {
        strategy: (st.config && st.config.strategy) || "xingfuli",
        priority: ((st.config && st.config.priority) || DEFAULT_SOURCE_PRIORITY).slice(),
        enabled_sources: ((st.config && st.config.enabled_sources) || DEFAULT_SOURCE_PRIORITY).slice(),
        min_samples_before_fallback: (st.config && st.config.min_samples_before_fallback) || 3,
      };
      const ckSel = $("cookieSourceSelect");
      if (ckSel && Array.from(ckSel.options).some((o) => o.value === state.sourceDraft.strategy)) {
        ckSel.value = state.sourceDraft.strategy;
      }
      if ($("cookieTestResult")) {
        $("cookieTestResult").className = "cookie-result hidden";
        $("cookieTestResult").textContent = "";
      }
      renderSourceModalState();
    } catch (err) {
      $("sourceListBox").innerHTML = `<div class="empty-hint" style="color:var(--warn)">读取数据源配置失败：${escapeHtml(err.message)}</div>`;
    }
  }

  async function handleSaveSources() {
    if (!state.sourceDraft) return;
    const btn = $("btnSaveSources");
    btn.disabled = true;
    btn.textContent = "保存中…";
    try {
      const minSamples = Math.max(1, Math.min(20, Number(($("srcMinSamples") && $("srcMinSamples").value) || 3)));
      const st = await api("/api/sources", {
        method: "POST",
        body: JSON.stringify({
          strategy: state.sourceDraft.strategy,
          priority: state.sourceDraft.priority,
          enabled_sources: state.sourceDraft.enabled_sources,
          min_samples_before_fallback: minSamples,
        }),
      });
      state.sourceCatalog = st.sources || [];
      state.sourceAlerts = st.alerts || [];
      state.sourceDraft = {
        strategy: st.config.strategy,
        priority: st.config.priority.slice(),
        enabled_sources: st.config.enabled_sources.slice(),
        min_samples_before_fallback: st.config.min_samples_before_fallback,
      };
      renderSourceModalState();
      await refreshOverview(true);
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
      state.sourceCatalog = st.sources || [];
      state.sourceAlerts = st.alerts || [];
      renderSourceModalState();
      await refreshOverview(true);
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
        state.sourceAlerts = res.telemetry.alerts || state.sourceAlerts;
        const stFresh = await api("/api/sources").catch(() => null);
        if (stFresh) {
          state.sourceCatalog = stFresh.sources || state.sourceCatalog;
          state.sourceAlerts = stFresh.alerts || state.sourceAlerts;
          renderSourceModalState();
          updateTopbarSourcePill(stFresh.config, stFresh.sources, stFresh.telemetry);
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

  function bindEvents() {
    bindSpecularSurfaces();
    window.addEventListener("resize", updateAllGliders);

    $("sidebarFilter").addEventListener("input", () => {
      renderSidebar();
      if (state.viewMode === "leaderboard") renderOverviewPanorama();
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
          updateSegmentedGlider("macroTrendTabs");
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

    $("lbSortTabs").querySelectorAll(".seg-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        $("lbSortTabs").querySelectorAll(".seg-btn").forEach((b) => {
          const active = b === btn;
          b.classList.toggle("active", active);
          b.setAttribute("aria-selected", String(active));
        });
        state.lbSort = btn.dataset.lbsort;
        updateSegmentedGlider("lbSortTabs");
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
        updateSegmentedGlider("trendMetricTabs");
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
      state.includeExcluded = ev.target.checked;
      if (state.selectedId) {
        const res = await api(
          `/api/communities/${state.selectedId}/listings?include_excluded=${state.includeExcluded ? 1 : 0}`
        );
        state.selectedListings = res.listings || [];
        renderListingsAudit();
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

    $("btnOpenAdd").addEventListener("click", () => openAddModal("single"));
    if ($("btnOpenExpandFromDist")) {
      $("btnOpenExpandFromDist").addEventListener("click", () => {
        const presetDist = state.selectedDistrict !== "ALL" ? state.selectedDistrict : "高新区";
        openAddModal("expand", presetDist, true);
      });
    }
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
      await api(`/api/communities/${item.community.id}`, {
        method: "PATCH",
        body: JSON.stringify({ enabled: nextState }),
      });
      await refreshOverview(true);
      showToast(nextState ? "已恢复每日自动采集" : "已暂停每日自动采集");
    });

    $("btnDeleteComm").addEventListener("click", async () => {
      const item = getSelectedItem();
      if (!item) return;
      if (!confirm(`确认删除监控项「${item.community.display_name}」及其历史记录吗？`)) return;
      await api(`/api/communities/${item.community.id}`, { method: "DELETE" });
      await refreshOverview(false);
      showToast("已删除该监控项");
    });

    if ($("btnOpenSources")) $("btnOpenSources").addEventListener("click", openSourceModal);
    if ($("syncAlertBadge")) $("syncAlertBadge").addEventListener("click", openSourceModal);
    if ($("sourceStrategyGrid")) {
      $("sourceStrategyGrid").querySelectorAll(".strategy-card").forEach((card) => {
        card.addEventListener("click", () => {
          if (!state.sourceDraft) return;
          state.sourceDraft.strategy = card.dataset.strategy;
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
    if ($("sourceModal")) $("sourceModal").addEventListener("click", (event) => {
      const button = event.target.closest("button[data-beike-access]");
      if (button && !button.disabled) {
        verifyBeikeAccess(button.dataset.beikeAccess, button.closest("#sourceListBox") ? "card" : "editor");
      }
    });
    if ($("btnOpenCookieLogin")) $("btnOpenCookieLogin").addEventListener("click", handleOpenCookieLogin);
    if ($("btnRunSourceProbe")) $("btnRunSourceProbe").addEventListener("click", handleRunSourceProbe);
    if ($("probeCity")) $("probeCity").addEventListener("input", (ev) => loadCityDatalist(ev.target.value));
    if ($("probeKeyword")) {
      $("probeKeyword").addEventListener("keydown", (ev) => {
        if (ev.key === "Enter") {
          ev.preventDefault();
          handleRunSourceProbe();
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

    $("btnOpenSchedule").addEventListener("click", openScheduleModal);
    $("btnOpenScheduleFoot").addEventListener("click", openScheduleModal);
    $("btnOpenDesktopModal").addEventListener("click", openDesktopModal);

    const openSettingsToggle = () => {
      if (state.viewMode === "settings") {
        switchWorkspaceView(state.previousViewMode || "overview", true);
      } else {
        switchWorkspaceView("settings", true);
      }
    };
    if ($("btnOpenSettings")) $("btnOpenSettings").addEventListener("click", openSettingsToggle);
    if ($("btnOpenSettingsFoot")) $("btnOpenSettingsFoot").addEventListener("click", () => switchWorkspaceView("settings", true));
    if ($("btnBackFromSettings")) {
      $("btnBackFromSettings").addEventListener("click", () => {
        switchWorkspaceView(state.previousViewMode || "overview", true);
      });
    }
    if ($("settingsThemeModeList")) {
      $("settingsThemeModeList").querySelectorAll("[data-set-tmode]").forEach((row) => {
        row.addEventListener("click", () => {
          applyTheme(row.dataset.setTmode, state.themePalette, { animate: true, notify: true });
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
    if ($("btnSettingsOpenSources")) $("btnSettingsOpenSources").addEventListener("click", openSourceModal);
    if ($("btnSettingsOpenSchedule")) $("btnSettingsOpenSchedule").addEventListener("click", openScheduleModal);
    if ($("btnSettingsOpenDesktop")) $("btnSettingsOpenDesktop").addEventListener("click", openDesktopModal);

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
      await api("/api/schedule", {
        method: "POST",
        body: JSON.stringify({ action: "uninstall" }),
      });
      showToast("已移除每日定时任务");
      await refreshOverview(true);
      await openScheduleModal();
    });

    document.querySelectorAll("[data-close-modal]").forEach((btn) => {
      btn.addEventListener("click", () => closeModal(btn.dataset.closeModal));
    });

    document.querySelectorAll(".modal-backdrop").forEach((bd) => {
      bd.addEventListener("click", (ev) => {
        if (ev.target === bd) closeModal(bd.id);
      });
    });

    $("btnThemeQuickToggle").addEventListener("click", toggleLightDark);

    $("btnThemePopover").addEventListener("click", (ev) => {
      ev.stopPropagation();
      const pop = $("themePopover");
      setThemePopoverOpen(pop.classList.contains("hidden"));
    });

    $("themePopover").addEventListener("click", (ev) => {
      ev.stopPropagation();
    });

    document.querySelectorAll("#themeModeTabs .seg-btn").forEach((btn) => {
      btn.addEventListener("click", (ev) => {
        ev.stopPropagation();
        applyTheme(btn.dataset.tmode, state.themePalette, { animate: true, notify: true });
      });
    });

    document.addEventListener("click", async (ev) => {
      const dock = $("themeDock");
      if (dock && !dock.contains(ev.target)) {
        setThemePopoverOpen(false);
      }

      if (!isTauriApp()) return;

      const expLink = ev.target && ev.target.closest ? ev.target.closest('a[href^="/api/export"]') : null;
      if (expLink) {
        ev.preventDefault();
        const u = new URL(expLink.getAttribute("href"), "http://tauri.localhost");
        const format = u.searchParams.get("format") || "csv";
        const cidStr = u.searchParams.get("community_id");
        const daysStr = u.searchParams.get("days");
        await exportNativeData(format, cidStr ? Number(cidStr) : null, daysStr ? Number(daysStr) : 365);
        return;
      }

      const extLink = ev.target && ev.target.closest ? ev.target.closest("a.listing-link") : null;
      if (extLink && extLink.href && extLink.href.startsWith("http")) {
        ev.preventDefault();
        openExternalUrl(extLink.href);
      }
    });

    document.addEventListener("keydown", (ev) => {
      if (ev.key === "Escape") {
        closeDesktopMenus();
        setThemePopoverOpen(false);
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
        refreshOverview(true).then(() => showToast("已刷新最新数据"));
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

  async function exportNativeData(format = "csv", communityId = null, days = 365) {
    if (!isTauriApp()) {
      const qs = new URLSearchParams({ format, days: String(days) });
      if (communityId != null) qs.set("community_id", String(communityId));
      window.location.href = `/api/export?${qs.toString()}`;
      return;
    }
    try {
      const res = await getTauriInvoke()("export_data", {
        format,
        communityId,
        days,
      });
      const blob = new Blob([res.content || ""], {
        type: format === "json" ? "application/json;charset=utf-8" : "text/csv;charset=utf-8",
      });
      const blobUrl = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = blobUrl;
      a.download = res.filename || "home_viewer_export.csv";
      document.body.appendChild(a);
      a.click();
      a.remove();
      setTimeout(() => URL.revokeObjectURL(blobUrl), 1500);
      showToast(`已导出 ${a.download}`);
    } catch (err) {
      showToast(`导出失败：${err.message || err}`);
    }
  }

  function applyWindowChromeState(maximized, pinned) {
    state.windowMaximized = Boolean(maximized);
    state.windowPinned = Boolean(pinned);
    document.documentElement.classList.toggle("is-maximized", state.windowMaximized);
    const maxBtn = $("btnWinMaximize");
    if (maxBtn) {
      maxBtn.title = state.windowMaximized ? "还原窗口" : "最大化";
      maxBtn.setAttribute("aria-label", state.windowMaximized ? "还原窗口" : "最大化");
    }
    const pinBtn = $("btnWinPin");
    if (pinBtn) {
      pinBtn.classList.toggle("is-pinned", state.windowPinned);
      pinBtn.setAttribute("aria-pressed", String(state.windowPinned));
      pinBtn.title = state.windowPinned ? "已置顶（点击取消）" : "窗口始终置顶";
    }
    const pinItem = $("menuItemPin");
    if (pinItem) {
      pinItem.classList.toggle("is-checked", state.windowPinned);
      pinItem.setAttribute("aria-checked", String(state.windowPinned));
    }
  }

  async function syncDesktopWindowState() {
    const invoke = getTauriInvoke();
    if (!invoke) return;
    try {
      const st = await invoke("window_get_state");
      if (st) applyWindowChromeState(st.maximized, st.always_on_top);
    } catch (err) {
      console.warn("[home-viewer] window_get_state failed:", err);
    }
  }

  function updateTitlebarContext() {
    const pill = $("todaySubtitle");
    if (!pill) return;
    const ov = state.overview;
    if (!ov) {
      pill.textContent = "载入中…";
      return;
    }
    const scope = state.selectedDistrict === "ALL" ? "全城" : state.selectedDistrict;
    if (state.viewMode === "settings") {
      const ver = (state.updateStatus && state.updateStatus.current_version) || "0.2.1";
      pill.textContent = `设置与版本更新 · v${ver}`;
      return;
    }
    if (state.viewMode === "detail") {
      const item = getSelectedItem();
      if (item) {
        const c = item.community;
        const s = item.latest;
        const yieldTxt = s && s.annual_yield_pct != null ? ` · 毛 ${fmt(s.annual_yield_pct, 2, "%")}` : "";
        pill.textContent = `${c.district || c.city} · ${c.display_name}${yieldTxt}`;
        return;
      }
    }
    pill.textContent = `${ov.today || ""} · ${scope} ${ov.total_communities} 项`;
  }

  function syncDesktopMenuStates() {
    const hasSelected = Boolean(getSelectedItem());
    const editItem = $("menuItemEditComm");
    const exportOne = $("menuItemExportOne");
    const syncOne = $("menuItemSyncOne");
    if (editItem) editItem.disabled = !hasSelected;
    if (exportOne) exportOne.disabled = !hasSelected;
    if (syncOne) syncOne.disabled = !hasSelected;

    const excItem = $("menuItemExcluded");
    if (excItem) {
      excItem.classList.toggle("is-checked", Boolean(state.includeExcluded));
      excItem.setAttribute("aria-checked", String(Boolean(state.includeExcluded)));
    }
    applyWindowChromeState(state.windowMaximized, state.windowPinned);
  }

  function closeDesktopMenus() {
    state.openDesktopMenu = null;
    document.querySelectorAll("#desktopTitlebar .dtb-menu-group").forEach((grp) => {
      grp.classList.remove("open");
      const trig = grp.querySelector("[data-menu-trigger]");
      const panel = grp.querySelector(".dtb-dropdown");
      if (trig) trig.setAttribute("aria-expanded", "false");
      if (panel) panel.classList.add("hidden");
    });
  }

  function openDesktopMenu(menuKey) {
    if (!menuKey) {
      closeDesktopMenus();
      return;
    }
    setThemePopoverOpen(false);
    syncDesktopMenuStates();
    state.openDesktopMenu = menuKey;
    document.querySelectorAll("#desktopTitlebar .dtb-menu-group").forEach((grp) => {
      const active = grp.dataset.menu === menuKey;
      grp.classList.toggle("open", active);
      const trig = grp.querySelector("[data-menu-trigger]");
      const panel = grp.querySelector(".dtb-dropdown");
      if (trig) trig.setAttribute("aria-expanded", String(active));
      if (panel) panel.classList.toggle("hidden", !active);
    });
  }

  async function toggleWindowMaximize() {
    const invoke = getTauriInvoke();
    if (!invoke) return;
    try {
      const next = await invoke("window_toggle_maximize");
      applyWindowChromeState(next, state.windowPinned);
    } catch (err) {
      showToast(`窗口切换失败：${err}`);
    }
  }

  async function toggleWindowPin() {
    const invoke = getTauriInvoke();
    if (!invoke) return;
    try {
      const next = await invoke("window_toggle_pin");
      applyWindowChromeState(state.windowMaximized, next);
      showToast(next ? "已将窗口设为始终置顶" : "已取消窗口置顶");
    } catch (err) {
      showToast(`置顶切换失败：${err}`);
    }
  }

  async function runDesktopMenuAction(action) {
    closeDesktopMenus();
    const invoke = getTauriInvoke();
    switch (action) {
      case "edit-community":
        if (getSelectedItem()) openEditModal();
        break;
      case "export-one-csv":
        if (state.selectedId) await exportNativeData("csv", state.selectedId, 365);
        break;
      case "export-all-csv":
        await exportNativeData("csv", null, 365);
        break;
      case "open-sources":
        openSourceModal();
        break;
      case "open-settings":
        switchWorkspaceView("settings", true);
        break;
      case "open-schedule":
        openScheduleModal();
        break;
      case "open-desktop":
        openDesktopModal();
        break;
      case "refresh-view":
        await refreshOverview(true);
        showToast("已刷新本地最新数据");
        break;
      case "sync-one":
        if (state.selectedId) $("btnSyncOne").click();
        break;
      case "toggle-excluded": {
        const chk = $("chkIncludeExcluded");
        if (chk) {
          chk.checked = !state.includeExcluded;
          chk.dispatchEvent(new Event("change"));
        }
        break;
      }
      case "win-pin":
        await toggleWindowPin();
        break;
      case "win-close":
        if (invoke) invoke("window_close").catch(() => {});
        break;
      case "reload-ui":
        window.location.reload();
        break;
      default:
        break;
    }
  }

  function bindDesktopTitlebarMenus(bar) {
    bar.querySelectorAll("[data-menu-trigger]").forEach((btn) => {
      const key = btn.dataset.menuTrigger;
      btn.addEventListener("click", (ev) => {
        ev.stopPropagation();
        if (state.openDesktopMenu === key) {
          closeDesktopMenus();
        } else {
          openDesktopMenu(key);
        }
      });
    });

    bar.querySelectorAll("[data-menu-action]").forEach((item) => {
      item.addEventListener("click", (ev) => {
        ev.stopPropagation();
        if (item.disabled) return;
        runDesktopMenuAction(item.dataset.menuAction);
      });
    });

    document.addEventListener("click", (ev) => {
      if (state.openDesktopMenu && !bar.contains(ev.target)) {
        closeDesktopMenus();
      }
    });
    window.addEventListener("blur", closeDesktopMenus);
  }

  function bindTauriWindowControls(bar, invoke) {
    bar.addEventListener("mousedown", (ev) => {
      if (ev.button !== 0) return;
      if (ev.target.closest("button, a, input, select, .primary-nav, .theme-dock, .dtb-menu-group, .dtb-controls")) return;
      closeDesktopMenus();
      if (ev.detail === 2) {
        toggleWindowMaximize();
      } else if (invoke) {
        invoke("window_start_dragging").catch(() => {});
      }
    });

    $("btnWinPin").addEventListener("click", (ev) => {
      ev.stopPropagation();
      toggleWindowPin();
    });
    $("btnWinMinimize").addEventListener("click", (ev) => {
      ev.stopPropagation();
      closeDesktopMenus();
      if (invoke) invoke("window_minimize").catch(() => {});
    });
    $("btnWinMaximize").addEventListener("click", (ev) => {
      ev.stopPropagation();
      closeDesktopMenus();
      toggleWindowMaximize();
    });
    $("btnWinClose").addEventListener("click", (ev) => {
      ev.stopPropagation();
      if (invoke) invoke("window_close").catch(() => {});
    });

    let resizeSyncTimer = null;
    window.addEventListener("resize", () => {
      clearTimeout(resizeSyncTimer);
      resizeSyncTimer = setTimeout(syncDesktopWindowState, 90);
    });
  }

  function initDesktopTitlebar() {
    const bar = $("desktopTitlebar");
    if (!bar) return;
    const inTauri = isTauriApp();
    if (inTauri) document.documentElement.classList.add("is-tauri");

    bindDesktopTitlebarMenus(bar);
    if (!inTauri) {
      updateTitlebarContext();
      return;
    }

    bindTauriWindowControls(bar, getTauriInvoke());
    syncDesktopWindowState();
    updateTitlebarContext();
  }

  async function init() {
    initTheme();
    initDesktopTitlebar();
    bindEvents();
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
})();
