use chrono::Local;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const APP_NAME: &str = "小区租售比监测台";
pub const TASK_NAME: &str = "HomeViewerDailySync";
pub const DEFAULT_HOST: &str = "127.0.0.1";
pub const DEFAULT_PORT: u16 = 8765;
pub const DEFAULT_SCHEDULE_TIME: &str = "09:30";

pub const HTTP_TIMEOUT_SECS: u64 = 15;
pub const REQUEST_DELAY_MS: u64 = 350;
pub const MAX_RETRIES: usize = 3;

pub const DESKTOP_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
pub const MOBILE_UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1";

pub const DEFAULT_AREA_BUCKETS: &[(i32, i32)] = &[
    (0, 50),
    (50, 70),
    (70, 90),
    (90, 110),
    (110, 130),
    (130, 200),
    (200, 999),
];

pub const SALE_EXCLUDE_TITLE_KEYWORDS: &[&str] = &["法拍", "司法拍", "拍卖房", "抵债房", "查封"];

pub const RENT_SHARED_KEYWORDS: &[&str] = &[
    "合租", "次卧", "主卧招租", "单间出租", "床位", "1户合租", "2户合租", "3户合租", "4户合租",
];

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub root_dir: PathBuf,
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    pub log_dir: PathBuf,
    pub frontend_dir: PathBuf,
    pub exe_path: PathBuf,
}

impl AppPaths {
    /// Resolve application paths cleanly whether launched from project root,
    /// `src-tauri/target/release/`, or Windows Task Scheduler.
    pub fn resolve() -> Self {
        let exe_path = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("home-viewer.exe"));
        let root_dir = Self::detect_root_dir(&exe_path);

        let data_dir = std::env::var("HOME_VIEWER_DATA_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| root_dir.join("data"));

        let db_path = std::env::var("HOME_VIEWER_DB_PATH")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| data_dir.join("home_viewer.db"));

        let log_dir = std::env::var("HOME_VIEWER_LOG_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| root_dir.join("logs"));

        let frontend_dir = root_dir.join("frontend");

        Self {
            root_dir,
            data_dir,
            db_path,
            log_dir,
            frontend_dir,
            exe_path,
        }
    }

    fn detect_root_dir(exe_path: &Path) -> PathBuf {
        if let Ok(env_root) = std::env::var("HOME_VIEWER_ROOT") {
            let p = PathBuf::from(env_root);
            if p.is_dir() {
                return p;
            }
        }

        // 1. Portable / dev-workspace detection (project_root/home-viewer.exe or target/{debug,release}/)
        if let Some(exe_dir) = exe_path.parent() {
            for anc in exe_dir.ancestors().take(5) {
                if anc.join("data").join("home_viewer.db").exists()
                    || (anc.join("frontend").join("index.html").exists() && anc.join("src-tauri").is_dir())
                {
                    return anc.to_path_buf();
                }
            }
        }

        if let Ok(cwd) = std::env::current_dir() {
            for anc in cwd.ancestors().take(3) {
                if anc.join("data").join("home_viewer.db").exists()
                    || (anc.join("frontend").join("index.html").exists() && anc.join("src-tauri").is_dir())
                {
                    return anc.to_path_buf();
                }
            }
        }

        // 2. Installed desktop app bundle (macOS /Applications/*.app or Windows Program Files / NSIS / MSI):
        // always store SQLite DB & logs in a guaranteed writable per-user application data directory.
        Self::default_user_data_root().unwrap_or_else(|| {
            std::env::current_dir()
                .ok()
                .or_else(|| exe_path.parent().map(|p| p.to_path_buf()))
                .unwrap_or_else(|| PathBuf::from("."))
        })
    }

    fn default_user_data_root() -> Option<PathBuf> {
        #[cfg(target_os = "macos")]
        {
            return std::env::var("HOME")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(|h| {
                    PathBuf::from(h)
                        .join("Library")
                        .join("Application Support")
                        .join("com.homeviewer.desktop")
                });
        }
        #[cfg(target_os = "windows")]
        {
            return std::env::var("LOCALAPPDATA")
                .or_else(|_| std::env::var("APPDATA"))
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(|base| PathBuf::from(base).join("HomeViewer"));
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
                if !xdg.trim().is_empty() {
                    return Some(PathBuf::from(xdg).join("home-viewer"));
                }
            }
            return std::env::var("HOME")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(|h| PathBuf::from(h).join(".local").join("share").join("home-viewer"));
        }
    }

    pub fn daily_log_path(&self) -> PathBuf {
        self.log_dir.join("daily_sync.log")
    }

    pub fn icon_path(&self) -> PathBuf {
        let p1 = self.root_dir.join("assets").join("home_viewer.ico");
        if p1.exists() {
            return p1;
        }
        let p2 = self.root_dir.join("src-tauri").join("icons").join("icon.ico");
        if p2.exists() {
            return p2;
        }
        p1
    }

    pub fn preferred_launch_exe(&self) -> PathBuf {
        let root_exe = self.root_dir.join("home-viewer.exe");
        if root_exe.exists() {
            return root_exe;
        }
        self.exe_path.clone()
    }
}

pub fn now_iso() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

pub fn today_str() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

pub fn append_log(log_path: &Path, level: &str, msg: &str) {
    if let Some(parent) = log_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    // Lightweight rotation at 2MB
    if let Ok(meta) = fs::metadata(log_path) {
        if meta.len() > 2 * 1024 * 1024 {
            let bak = log_path.with_extension("log.1");
            let _ = fs::rename(log_path, bak);
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_path) {
        let ts = now_iso();
        let _ = writeln!(f, "{ts} [{level}] home_viewer: {msg}");
    }
}
