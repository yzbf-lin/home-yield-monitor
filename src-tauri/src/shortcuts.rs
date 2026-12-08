use crate::config::{AppPaths, APP_NAME};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
#[cfg(target_os = "windows")]
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(target_os = "windows")]
pub(crate) fn ps_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

#[cfg(target_os = "windows")]
pub(crate) fn run_powershell(script: &str) -> std::io::Result<std::process::Output> {
    let mut cmd = Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        script,
    ]);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.output()
}

pub(crate) fn open_external_url(url: &str) -> Result<(), String> {
    let url = url::Url::parse(url).map_err(|_| "无效的网页地址".to_string())?;
    if !matches!(url.scheme(), "https" | "http") || !url.has_host() {
        return Err("仅允许打开 HTTP/HTTPS 链接".to_string());
    }
    #[cfg(target_os = "windows")]
    {
        use std::ptr::{null, null_mut};
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

        let address: Vec<u16> = url.as_str().encode_utf16().chain(Some(0)).collect();
        // Pass the URL as one document to the registered browser. It may contain
        // percent-encoded Chinese or query parameters and is never a shell command.
        let result = unsafe {
            ShellExecuteW(null_mut(), null(), address.as_ptr(), null(), null(), SW_SHOWNORMAL)
        } as isize;
        if result <= 32 {
            return Err(format!("无法打开系统浏览器（Windows 错误 {result}）"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(url.as_str())
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(url.as_str())
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn shortcut_paths(paths: &AppPaths) -> BTreeMap<&'static str, PathBuf> {
    let mut map = BTreeMap::new();
    map.insert("workspace", paths.root_dir.join(format!("{APP_NAME}.lnk")));
    if let Ok(appdata) = std::env::var("APPDATA") {
        map.insert(
            "start_menu",
            PathBuf::from(appdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
                .join(format!("{APP_NAME}.lnk")),
        );
    }
    if let Ok(up) = std::env::var("USERPROFILE") {
        map.insert(
            "desktop",
            PathBuf::from(up).join("Desktop").join(format!("{APP_NAME}.lnk")),
        );
    }
    map
}

pub fn get_desktop_status(paths: &AppPaths) -> Value {
    let s_paths = shortcut_paths(paths);
    let exe = paths.preferred_launch_exe();
    let icon = paths.icon_path();

    let mut shortcuts_map = serde_json::Map::new();
    for (key, p) in s_paths {
        shortcuts_map.insert(
            key.to_string(),
            json!({
                "path": p.to_string_lossy().to_string(),
                "exists": p.exists(),
            }),
        );
    }

    let runtime_label = if cfg!(target_os = "macos") {
        "Tauri v2 (Rust + macOS WKWebView)"
    } else if cfg!(target_os = "windows") {
        "Tauri v2 (Rust + Windows WebView2)"
    } else {
        "Tauri v2 (Rust + WebKitGTK)"
    };

    json!({
        "platform": std::env::consts::OS,
        "runtime": runtime_label,
        "native_exe": exe.to_string_lossy().to_string(),
        "exe_exists": exe.exists(),
        "icon_path": icon.to_string_lossy().to_string(),
        "icon_exists": icon.exists(),
        "data_db_path": paths.db_path.to_string_lossy().to_string(),
        "shortcuts": shortcuts_map,
    })
}

#[cfg(target_os = "windows")]
fn create_windows_lnk(lnk_path: &Path, target_exe: &Path, workdir: &Path, icon_path: &Path) -> Result<(), String> {
    if let Some(parent) = lnk_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let icon_loc = if icon_path.exists() {
        format!("{},0", icon_path.to_string_lossy())
    } else {
        format!("{},0", target_exe.to_string_lossy())
    };
    let ps_script = format!(
        "$WshShell = New-Object -ComObject WScript.Shell; \
         $Sc = $WshShell.CreateShortcut({}); \
         $Sc.TargetPath = {}; \
         $Sc.WorkingDirectory = {}; \
         $Sc.IconLocation = {}; \
         $Sc.Description = {}; \
         $Sc.Save()",
        ps_single_quote(&lnk_path.to_string_lossy()),
        ps_single_quote(&target_exe.to_string_lossy()),
        ps_single_quote(&workdir.to_string_lossy()),
        ps_single_quote(&icon_loc),
        ps_single_quote(&format!("{APP_NAME}（原生 Tauri 桌面版）")),
    );

    let out = run_powershell(&ps_script).map_err(|e| e.to_string())?;
    if !out.status.success() || !lnk_path.exists() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        return Err(format!("创建快捷方式失败: {} {}", stderr.trim(), stdout.trim()));
    }
    Ok(())
}

pub fn install_desktop_shortcuts(
    paths: &AppPaths,
    workspace: bool,
    start_menu: bool,
    desktop: bool,
) -> Value {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (paths, workspace, start_menu, desktop);
        json!({"ok": false, "error": "仅支持 Windows 创建 .lnk 快捷方式"})
    }

    #[cfg(target_os = "windows")]
    {
        let exe = paths.preferred_launch_exe();
        let icon = paths.icon_path();
        let s_paths = shortcut_paths(paths);
        let mut created = Vec::new();

        for (key, enabled) in [
            ("workspace", workspace),
            ("start_menu", start_menu),
            ("desktop", desktop),
        ] {
            if enabled {
                if let Some(p) = s_paths.get(key) {
                    if let Err(e) = create_windows_lnk(p, &exe, &paths.root_dir, &icon) {
                        return json!({"ok": false, "error": e, "status": get_desktop_status(paths)});
                    }
                    created.push(json!({"target": key, "path": p.to_string_lossy().to_string()}));
                }
            }
        }

        json!({
            "ok": true,
            "created": created,
            "status": get_desktop_status(paths),
        })
    }
}

pub fn uninstall_desktop_shortcuts(
    paths: &AppPaths,
    workspace: bool,
    start_menu: bool,
    desktop: bool,
) -> Value {
    let s_paths = shortcut_paths(paths);
    let mut removed = Vec::new();
    for (key, enabled) in [
        ("workspace", workspace),
        ("start_menu", start_menu),
        ("desktop", desktop),
    ] {
        if enabled {
            if let Some(p) = s_paths.get(key) {
                if p.exists() && fs::remove_file(p).is_ok() {
                    removed.push(p.to_string_lossy().to_string());
                }
            }
        }
    }
    json!({
        "ok": true,
        "removed": removed,
        "status": get_desktop_status(paths),
    })
}

pub(crate) fn manage_desktop_shortcut_action(
    paths: &AppPaths,
    payload: &Value,
) -> Result<Value, String> {
    let action = payload
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("install");
    match action {
        "install" => Ok(install_desktop_shortcuts(
            paths,
            payload
                .get("workspace")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            payload
                .get("start_menu")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            payload
                .get("desktop")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
        )),
        "uninstall" => Ok(uninstall_desktop_shortcuts(
            paths,
            payload
                .get("workspace")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            payload
                .get("start_menu")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            payload
                .get("desktop")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
        )),
        other => Err(format!("不支持的动作: {other}")),
    }
}
