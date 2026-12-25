import {
  APP_VERSION_FALLBACK,
  THEME_PALETTES,
  THEME_CHROME_COLORS,
  fmt,
} from "./format.js";
import { getTauriInvoke, isTauriApp, isDesktopMode } from "./api.js";
import { state, getSelectedItem, $, REDUCED_MOTION, showToast } from "./ui.js";

let themeMode = "light";
let themePalette = "tailwind-emerald";
let themeTransitionTimer = null;
let windowMaximized = false;
let windowPinned = false;
let onThemeChangeCb = null;

const systemDarkQuery =
  typeof window !== "undefined" && window.matchMedia
    ? window.matchMedia("(prefers-color-scheme: dark)")
    : null;

function resolveThemeMode(mode) {
  if (mode === "system") {
    return systemDarkQuery && systemDarkQuery.matches ? "dark" : "light";
  }
  return mode === "dark" ? "dark" : "light";
}

export function findPalette(paletteId) {
  return THEME_PALETTES.find((p) => p.id === paletteId) || THEME_PALETTES[0];
}

export function getThemeState() {
  return {
    mode: themeMode,
    palette: themePalette,
    resolved: resolveThemeMode(themeMode),
  };
}

export function applyTheme(mode, paletteId, opts = {}) {
  const safeMode = ["light", "dark", "system"].includes(mode) ? mode : "light";
  const pal = findPalette(paletteId);
  const resolved = resolveThemeMode(safeMode);

  themeMode = safeMode;
  themePalette = pal.id;

  const root = document.documentElement;
  if (opts.animate && !REDUCED_MOTION) {
    root.classList.add("theme-transitioning");
    clearTimeout(themeTransitionTimer);
    themeTransitionTimer = setTimeout(() => {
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

  const quickBtn = $("btnThemeQuickToggle");
  if (quickBtn) {
    quickBtn.title = resolved === "dark" ? "切换为亮色主题 (Ctrl+Shift+D)" : "切换为深色主题 (Ctrl+Shift+D)";
    quickBtn.setAttribute("aria-label", quickBtn.title);
  }

  if (onThemeChangeCb) onThemeChangeCb(getThemeState());

  if (opts.notify) {
    showToast(`已切换：${pal.name} · ${resolved === "dark" ? "深色" : "亮色"}（${pal.source}）`);
  }
}

export function initTheme({ onThemeChange } = {}) {
  if (onThemeChange) onThemeChangeCb = onThemeChange;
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
      if (themeMode === "system") {
        applyTheme("system", themePalette, { animate: true, notify: false });
      }
    });
  }
}

export function toggleLightDark() {
  const next = resolveThemeMode(themeMode) === "dark" ? "light" : "dark";
  applyTheme(next, themePalette, { animate: true, notify: true });
}

export function bindThemeEvents({ onThemeChange } = {}) {
  if (onThemeChange) onThemeChangeCb = onThemeChange;
  const quickBtn = $("btnThemeQuickToggle");
  if (quickBtn) quickBtn.addEventListener("click", toggleLightDark);
}

function applyWindowChromeState(maximized, pinned) {
  windowMaximized = Boolean(maximized);
  windowPinned = Boolean(pinned);
  document.documentElement.classList.toggle("is-maximized", windowMaximized);
  const maxBtn = $("btnWinMaximize");
  if (maxBtn) {
    maxBtn.title = windowMaximized ? "还原窗口" : "最大化";
    maxBtn.setAttribute("aria-label", windowMaximized ? "还原窗口" : "最大化");
  }
  const pinBtn = $("btnWinPin");
  if (pinBtn) {
    pinBtn.classList.toggle("is-pinned", windowPinned);
    pinBtn.setAttribute("aria-pressed", String(windowPinned));
    pinBtn.title = windowPinned ? "已置顶（点击取消）" : "窗口始终置顶";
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

export function updateTitlebarContext() {
  const pill = $("todaySubtitle");
  if (!pill) return;
  const ov = state.overview;
  if (!ov) {
    pill.textContent = "载入中…";
    return;
  }
  const scope = state.selectedDistrict === "ALL" ? "全城" : state.selectedDistrict;
  if (state.viewMode === "settings") {
    const ver = (state.updateStatus && state.updateStatus.current_version) || APP_VERSION_FALLBACK;
    pill.textContent = `设置与版本更新 · v${ver}`;
    return;
  }
  if (state.viewMode === "map") {
    const city = state.mapCity || (ov.items && ov.items[0] && ov.items[0].community.city) || "福州";
    pill.textContent = `${city}城市版图 · ${scope}`;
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

async function toggleWindowMaximize() {
  const invoke = getTauriInvoke();
  if (!invoke) return;
  try {
    const next = await invoke("window_toggle_maximize");
    applyWindowChromeState(next, windowPinned);
  } catch (err) {
    showToast(`窗口切换失败：${err}`);
  }
}

async function toggleWindowPin() {
  const invoke = getTauriInvoke();
  if (!invoke) return;
  try {
    const next = await invoke("window_toggle_pin");
    applyWindowChromeState(windowMaximized, next);
    showToast(next ? "已将窗口设为始终置顶" : "已取消窗口置顶");
  } catch (err) {
    showToast(`置顶切换失败：${err}`);
  }
}

function bindTauriWindowControls(bar, invoke) {
  bar.addEventListener("mousedown", (ev) => {
    if (ev.button !== 0) return;
    if (ev.target.closest("button, a, input, select, .primary-nav, .dtb-controls")) {
      return;
    }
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
    if (invoke) invoke("window_minimize").catch(() => {});
  });
  $("btnWinMaximize").addEventListener("click", (ev) => {
    ev.stopPropagation();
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

export function syncCloseButtonHint(closeToTray) {
  const closeBtn = $("btnWinClose");
  if (!closeBtn) return;
  const label = closeToTray ? "最小化到系统托盘（右键托盘图标可退出）" : "关闭";
  closeBtn.title = label;
  closeBtn.setAttribute("aria-label", label);
}

export function initDesktopTitlebar() {
  const bar = $("desktopTitlebar");
  if (!bar) return;
  const inTauri = isTauriApp();
  if (inTauri) document.documentElement.classList.add("is-tauri");

  if (!inTauri) {
    updateTitlebarContext();
    return;
  }

  bindTauriWindowControls(bar, getTauriInvoke());
  syncDesktopWindowState();
  updateTitlebarContext();
}
