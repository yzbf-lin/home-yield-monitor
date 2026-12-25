export function getTauriInvoke() {
  if (typeof window === "undefined") return null;
  if (window.__TAURI__ && window.__TAURI__.core && typeof window.__TAURI__.core.invoke === "function") {
    return window.__TAURI__.core.invoke;
  }
  if (window.__TAURI_INTERNALS__ && typeof window.__TAURI_INTERNALS__.invoke === "function") {
    return window.__TAURI_INTERNALS__.invoke;
  }
  return null;
}

export function isTauriApp() {
  return Boolean(getTauriInvoke());
}

export function isDesktopMode() {
  if (isTauriApp()) return true;
  if (typeof document !== "undefined" && document.documentElement.classList.contains("is-desktop")) {
    return true;
  }
  if (typeof window === "undefined") return false;
  return Boolean(
    (window.location && window.location.search && window.location.search.includes("mode=desktop")) ||
      (window.matchMedia && window.matchMedia("(display-mode: standalone)").matches)
  );
}

export async function tauriDispatch(url, opts = {}, invoke = getTauriInvoke()) {
  if (typeof invoke !== "function") {
    throw new Error("Tauri 原生接口不可用");
  }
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
    if (path === "/api/insights") {
      return invoke("get_market_insights");
    }
    if (path === "/api/alerts/config") {
      return invoke("get_alert_config");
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
    m = path.match(/^\/api\/communities\/(\d+)\/insights$/);
    if (m) {
      return invoke("get_community_insights", {
        communityId: Number(m[1]),
      });
    }
    if (path === "/api/sync/status") {
      return invoke("get_sync_status");
    }
    if (path === "/api/geo/city") {
      return invoke("get_city_map_boundary", {
        city: sp.get("city") || "",
      });
    }
    if (path === "/api/geo/geocode-status") {
      return invoke("get_geocode_status");
    }
    if (path === "/api/geo/tile-cache") {
      return invoke("get_map_tile_cache_stats");
    }
    if (path === "/api/schedule") {
      return invoke("get_schedule_status");
    }
    if (path === "/api/desktop/status") {
      return invoke("cmd_get_desktop_status");
    }
    if (path === "/api/desktop/behavior") {
      return invoke("get_desktop_behavior");
    }
    if (path === "/api/app/update") {
      return invoke("get_app_update_status");
    }
    if (path === "/api/export") {
      const cidStr = sp.get("community_id");
      return invoke("export_data", {
        format: sp.get("format") || "csv",
        communityId: cidStr ? Number(cidStr) : null,
        days: sp.get("days") ? Number(sp.get("days")) : 365,
      });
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
    if (path === "/api/alerts/config") {
      return invoke("update_alert_config", { payload: body });
    }
    if (path === "/api/alerts/test") {
      return invoke("test_alert_delivery");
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
    if (path === "/api/desktop/behavior") {
      return invoke("update_desktop_behavior", { payload: body });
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
    if (path === "/api/geo/geocode") {
      return invoke("geocode_community", {
        communityId: Number(body.community_id || 0),
        force: Boolean(body.force),
      });
    }
    if (path === "/api/geo/geocode-batch") {
      return invoke("start_geocode_batch", {
        city: body.city || null,
        force: Boolean(body.force),
      });
    }
    if (path === "/api/geo/tile-cache/clear") {
      return invoke("clear_map_tile_cache");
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

export async function api(url, opts = {}) {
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

export function openExternalUrl(url) {
  if (!url || !/^https?:\/\//i.test(url)) return;
  const invoke = getTauriInvoke();
  if (invoke) {
    invoke("open_external_url", { url }).catch(() => {
      if (typeof window !== "undefined") window.open(url, "_blank", "noopener,noreferrer");
    });
  } else if (typeof window !== "undefined") {
    window.open(url, "_blank", "noopener,noreferrer");
  }
}

export async function loadMapTileSrc(layer, z, x, y, mime = "image/png", invoke = getTauriInvoke()) {
  if (typeof invoke === "function") {
    const raw = await invoke("get_map_tile", { layer, z, x, y });
    const bytes = raw instanceof ArrayBuffer || ArrayBuffer.isView(raw) ? raw : new Uint8Array(raw || []);
    const blob = new Blob([bytes], { type: mime });
    const url = URL.createObjectURL(blob);
    return {
      src: url,
      revoke: () => URL.revokeObjectURL(url),
    };
  }
  const qs = new URLSearchParams({
    layer: String(layer),
    z: String(z),
    x: String(x),
    y: String(y),
  });
  return {
    src: `/api/geo/tile?${qs.toString()}`,
    revoke: null,
  };
}

export async function hideWindowToTray() {
  const invoke = getTauriInvoke();
  if (!invoke) return false;
  await invoke("window_hide_to_tray");
  return true;
}

export async function exportNativeData(format = "csv", communityId = null, days = 365) {
  if (!isTauriApp()) {
    if (typeof window !== "undefined") {
      const qs = new URLSearchParams({ format, days: String(days) });
      if (communityId != null) qs.set("community_id", String(communityId));
      window.location.href = `/api/export?${qs.toString()}`;
    }
    return { ok: true, filename: null, delegated: true };
  }
  const res = await getTauriInvoke()("export_data", {
    format,
    communityId,
    days,
  });
  const filename =
    res.filename || (format === "json" ? "home_viewer_export.json" : "home_viewer_export.csv");
  const blob = new Blob([res.content || ""], {
    type: format === "json" ? "application/json;charset=utf-8" : "text/csv;charset=utf-8",
  });
  const blobUrl = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = blobUrl;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(blobUrl), 1500);
  return { ok: true, filename };
}
