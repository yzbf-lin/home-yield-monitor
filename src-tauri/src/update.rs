use crate::config::{now_iso, AppPaths};
use anyhow::{anyhow, Result};
use reqwest::blocking::Client;
use reqwest::header::{ACCEPT, USER_AGENT};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

const GITHUB_OWNER: &str = "yzbf-lin";
const GITHUB_REPO: &str = "home-yield-monitor";
const RELEASES_API_URL: &str =
    "https://api.github.com/repos/yzbf-lin/home-yield-monitor/releases/latest";
const RELEASES_PAGE_URL: &str = "https://github.com/yzbf-lin/home-yield-monitor/releases";
const TRUSTED_RELEASE_PREFIX: &str = "https://github.com/yzbf-lin/home-yield-monitor/releases/";
const TRUSTED_DOWNLOAD_PREFIX: &str =
    "https://github.com/yzbf-lin/home-yield-monitor/releases/download/";

const MAX_METADATA_BYTES: usize = 2 * 1024 * 1024;
const MAX_PACKAGE_BYTES: u64 = 256 * 1024 * 1024;
#[cfg(target_os = "windows")]
const DETACHED_PROCESS: u32 = 0x0000_0008;
#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InstallKind {
    PortableExe,
    NsisInstaller,
    Manual,
}

#[derive(Debug, Clone)]
struct ReleaseAssetInfo {
    name: String,
    url: String,
    size: u64,
    sha256: Option<String>,
    install_kind: InstallKind,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateStatus {
    pub state: String,
    pub current_version: String,
    pub latest_version: Option<String>,
    pub release_url: Option<String>,
    pub published_at: Option<String>,
    pub notes: Option<String>,
    pub platform: String,
    pub platform_supported: bool,
    pub can_install: bool,
    pub asset_name: Option<String>,
    pub sha256_verified: bool,
    pub reason: Option<String>,
    pub error: Option<String>,
    pub checked_at: Option<String>,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub download_progress: Option<f64>,
    pub downloaded: bool,
    pub restart_required: bool,
    pub app_info: Value,
    #[serde(skip)]
    asset: Option<ReleaseAssetInfo>,
    #[serde(skip)]
    package_path: Option<PathBuf>,
}

pub struct UpdateManager {
    paths: AppPaths,
    api_url: String,
    allow_untrusted_for_test: bool,
    http: Client,
    status: RwLock<UpdateStatus>,
    operation_lock: Mutex<()>,
}

impl UpdateManager {
    pub(crate) fn new(paths: AppPaths) -> Arc<Self> {
        Self::with_api_url(paths, RELEASES_API_URL.to_string(), false)
    }

    pub fn with_api_url(
        paths: AppPaths,
        api_url: String,
        allow_untrusted_for_test: bool,
    ) -> Arc<Self> {
        let platform = detect_platform();
        let http = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .expect("failed to build update http client");

        let app_info = json!({
            "product_name": "小区租售比日度监测台 (HomeViewer)",
            "version": env!("CARGO_PKG_VERSION"),
            "platform": platform,
            "repo_url": format!("https://github.com/{GITHUB_OWNER}/{GITHUB_REPO}"),
            "releases_url": RELEASES_PAGE_URL,
            "db_path": paths.db_path.display().to_string(),
            "log_dir": paths.log_dir.display().to_string(),
            "exe_path": paths.exe_path.display().to_string(),
            "is_debug_build": cfg!(debug_assertions),
        });

        Arc::new(Self {
            paths,
            api_url,
            allow_untrusted_for_test,
            http,
            operation_lock: Mutex::new(()),
            status: RwLock::new(UpdateStatus {
                state: "idle".to_string(),
                current_version: env!("CARGO_PKG_VERSION").to_string(),
                latest_version: None,
                release_url: Some(RELEASES_PAGE_URL.to_string()),
                published_at: None,
                notes: None,
                platform,
                platform_supported: false,
                can_install: false,
                asset_name: None,
                sha256_verified: false,
                reason: None,
                error: None,
                checked_at: None,
                downloaded_bytes: 0,
                total_bytes: None,
                download_progress: None,
                downloaded: false,
                restart_required: false,
                app_info,
                asset: None,
                package_path: None,
            }),
        })
    }

    fn read_status(&self) -> std::sync::RwLockReadGuard<'_, UpdateStatus> {
        self.status.read().unwrap_or_else(|e| e.into_inner())
    }

    fn write_status(&self) -> std::sync::RwLockWriteGuard<'_, UpdateStatus> {
        self.status.write().unwrap_or_else(|e| e.into_inner())
    }

    fn acquire_operation_lock(&self) -> Result<std::sync::MutexGuard<'_, ()>> {
        match self.operation_lock.try_lock() {
            Ok(g) => Ok(g),
            Err(std::sync::TryLockError::Poisoned(e)) => Ok(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => {
                Err(anyhow!("已有更新任务正在进行，请稍候"))
            }
        }
    }

    pub fn status(&self) -> UpdateStatus {
        self.read_status().clone()
    }

    pub fn check(&self) -> Result<UpdateStatus> {
        let _guard = self.acquire_operation_lock()?;
        {
            let mut st = self.write_status();
            st.state = "checking".to_string();
            st.error = None;
        }

        let res = self.check_inner();
        match res {
            Ok(st) => Ok(st),
            Err(err) => {
                let mut st = self.write_status();
                st.state = "error".to_string();
                st.error = Some(err.to_string());
                st.checked_at = Some(now_iso());
                Err(err)
            }
        }
    }

    fn check_inner(&self) -> Result<UpdateStatus> {
        let resp = self
            .http
            .get(&self.api_url)
            .header(
                USER_AGENT,
                format!("HomeViewer/{}", env!("CARGO_PKG_VERSION")),
            )
            .header(ACCEPT, "application/vnd.github+json")
            .send()
            .map_err(|e| anyhow!("无法连接 GitHub Releases：{e}"))?;

        let code = resp.status().as_u16();
        if code == 404 {
            let mut st = self.write_status();
            st.state = "up_to_date".to_string();
            st.latest_version = Some(st.current_version.clone());
            st.release_url = Some(RELEASES_PAGE_URL.to_string());
            st.published_at = None;
            st.notes = None;
            st.platform_supported = true;
            st.can_install = false;
            st.asset_name = None;
            st.asset = None;
            st.package_path = None;
            st.downloaded = false;
            st.downloaded_bytes = 0;
            st.total_bytes = None;
            st.download_progress = None;
            st.sha256_verified = false;
            st.error = None;
            st.checked_at = Some(now_iso());
            st.reason = Some(
                "当前 GitHub 仓库尚未发布正式 Release 版本；推送新版本标签（如 v0.2.0）后将自动检测更新。"
                    .to_string(),
            );
            return Ok(st.clone());
        }
        if code == 403 || code == 429 {
            return Err(anyhow!(
                "GitHub API 访问频次受限（HTTP {code}），请稍后再试或直接前往 Release 页面查看"
            ));
        }
        if !(200..300).contains(&code) {
            return Err(anyhow!("检查更新请求失败（HTTP {code}）"));
        }

        let body_bytes = read_bounded(resp, MAX_METADATA_BYTES)?;
        let release: Value = serde_json::from_slice(&body_bytes)
            .map_err(|e| anyhow!("解析发布清单 JSON 失败：{e}"))?;

        let tag_name = release
            .get("tag_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let latest_ver = normalize_version(tag_name)?;
        let latest_semver = parse_semver(&latest_ver)?;
        let current_ver = env!("CARGO_PKG_VERSION");
        let current_semver = parse_semver(current_ver)?;

        let release_url = release
            .get("html_url")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| {
                self.allow_untrusted_for_test || s.starts_with(TRUSTED_RELEASE_PREFIX)
            })
            .unwrap_or_else(|| RELEASES_PAGE_URL.to_string());
        let published_at = release
            .get("published_at")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let notes = release
            .get("body")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let assets = release
            .get("assets")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let platform = detect_platform();
        let chosen = select_platform_asset(&assets, &platform, self.allow_untrusted_for_test);

        let sha_map = self.fetch_sha256sums(&assets);

        let mut st = self.write_status();
        st.latest_version = Some(latest_ver.clone());
        st.release_url = Some(release_url);
        st.published_at = published_at;
        st.notes = notes;
        st.checked_at = Some(now_iso());
        st.error = None;
        st.downloaded = false;
        st.downloaded_bytes = 0;
        st.restart_required = false;
        st.package_path = None;
        st.sha256_verified = false;
        st.can_install = false;

        if latest_semver <= current_semver {
            st.state = "up_to_date".to_string();
            st.platform_supported = chosen.is_some();
            st.asset_name = chosen.as_ref().map(|a| a.name.clone());
            st.asset = None;
            st.total_bytes = None;
            st.download_progress = None;
            st.reason = Some(format!("当前 v{current_ver} 已是最新发布版本。"));
            return Ok(st.clone());
        }

        let Some(mut asset) = chosen else {
            st.state = "unsupported".to_string();
            st.platform_supported = false;
            st.asset_name = None;
            st.asset = None;
            st.total_bytes = None;
            st.download_progress = None;
            st.reason = Some(format!(
                "发现新版本 v{latest_ver}，但该版本暂未包含适用于 {platform} 的安装包，请前往 Release 页面查看。"
            ));
            return Ok(st.clone());
        };

        if let Some(expected_hash) = sha_map.get(&asset.name) {
            asset.sha256 = Some(expected_hash.clone());
        }

        st.platform_supported = true;
        st.asset_name = Some(asset.name.clone());
        st.total_bytes = if asset.size > 0 { Some(asset.size) } else { None };
        st.download_progress = Some(0.0);

        match check_auto_install_eligibility(asset.install_kind) {
            Ok(()) => {
                st.state = "available".to_string();
                st.can_install = true;
                st.reason = if asset.sha256.is_some() {
                    Some("支持应用内下载、SHA-256 完整性校验并一键重启替换。".to_string())
                } else {
                    Some("支持应用内下载并一键替换更新（该版本未附带 SHA256SUMS.txt）。".to_string())
                };
            }
            Err(reason_msg) => {
                st.state = if asset.install_kind == InstallKind::Manual {
                    "unsupported".to_string()
                } else {
                    "available".to_string()
                };
                st.can_install = false;
                st.reason = Some(reason_msg);
            }
        }
        st.asset = Some(asset);
        Ok(st.clone())
    }

    fn fetch_sha256sums(&self, assets: &[Value]) -> HashMap<String, String> {
        let Some(sum_asset) = assets.iter().find(|a| {
            a.get("name")
                .and_then(|v| v.as_str())
                .map(|n| n.eq_ignore_ascii_case("SHA256SUMS.txt"))
                .unwrap_or(false)
        }) else {
            return HashMap::new();
        };
        let Some(url) = sum_asset
            .get("browser_download_url")
            .and_then(|v| v.as_str())
        else {
            return HashMap::new();
        };
        if !self.allow_untrusted_for_test && !url.starts_with(TRUSTED_DOWNLOAD_PREFIX) {
            return HashMap::new();
        }
        let Ok(resp) = self
            .http
            .get(url)
            .header(
                USER_AGENT,
                format!("HomeViewer/{}", env!("CARGO_PKG_VERSION")),
            )
            .send()
        else {
            return HashMap::new();
        };
        if !resp.status().is_success() {
            return HashMap::new();
        }
        let Ok(bytes) = read_bounded(resp, 256 * 1024) else {
            return HashMap::new();
        };
        parse_sha256sums(&String::from_utf8_lossy(&bytes))
    }

    pub fn download(&self) -> Result<UpdateStatus> {
        let _guard = self.acquire_operation_lock()?;

        let (asset, version) = {
            let mut st = self.write_status();
            let asset = st
                .asset
                .clone()
                .ok_or_else(|| anyhow!("请先检查更新并确认存在可下载的新版本"))?;
            let version = st
                .latest_version
                .clone()
                .ok_or_else(|| anyhow!("缺少目标版本号"))?;
            st.state = "downloading".to_string();
            st.error = None;
            st.downloaded = false;
            st.downloaded_bytes = 0;
            st.download_progress = Some(0.0);
            st.sha256_verified = false;
            (asset, version)
        };

        let res = self.download_inner(&asset, &version);
        match res {
            Ok(st) => Ok(st),
            Err(err) => {
                let mut st = self.write_status();
                st.state = "error".to_string();
                st.error = Some(err.to_string());
                Err(err)
            }
        }
    }

    fn download_inner(&self, asset: &ReleaseAssetInfo, version: &str) -> Result<UpdateStatus> {
        if !self.allow_untrusted_for_test && !asset.url.starts_with(TRUSTED_DOWNLOAD_PREFIX) {
            return Err(anyhow!("更新包下载地址不在受信任的 GitHub Releases 域名下"));
        }
        if asset.size > MAX_PACKAGE_BYTES {
            return Err(anyhow!("更新包体积超出安全上限"));
        }

        let dir = self.paths.data_dir.join("updates").join(format!("v{version}"));
        fs::create_dir_all(&dir)?;
        let safe_name = Path::new(&asset.name)
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| anyhow!("无效的更新包文件名"))?;
        let final_path = dir.join(safe_name);
        let part_path = dir.join(format!("{safe_name}.part"));
        let _ = fs::remove_file(&part_path);

        let dl_client = Client::builder()
            .timeout(Duration::from_secs(300))
            .build()
            .map_err(|e| anyhow!("初始化下载客户端失败：{e}"))?;

        let mut resp = dl_client
            .get(&asset.url)
            .header(
                USER_AGENT,
                format!("HomeViewer/{}", env!("CARGO_PKG_VERSION")),
            )
            .send()
            .map_err(|e| anyhow!("下载更新包失败：{e}"))?;

        if !resp.status().is_success() {
            return Err(anyhow!("下载更新包失败（HTTP {}）", resp.status().as_u16()));
        }

        let total = resp
            .content_length()
            .filter(|&n| n > 0)
            .or((asset.size > 0).then_some(asset.size));
        if let Some(t) = total {
            if t > MAX_PACKAGE_BYTES {
                return Err(anyhow!("更新包响应体积超出安全上限"));
            }
            let mut st = self.write_status();
            st.total_bytes = Some(t);
        }

        let mut file = File::create(&part_path)?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        let mut downloaded: u64 = 0;

        loop {
            let n = resp
                .read(&mut buf)
                .map_err(|e| {
                    let _ = fs::remove_file(&part_path);
                    anyhow!("读取更新包数据流中断：{e}")
                })?;
            if n == 0 {
                break;
            }
            downloaded += n as u64;
            if downloaded > MAX_PACKAGE_BYTES {
                drop(file);
                let _ = fs::remove_file(&part_path);
                return Err(anyhow!("更新包体积超出安全上限，已中止下载"));
            }
            hasher.update(&buf[..n]);
            file.write_all(&buf[..n])?;

            let pct = total.map(|t| ((downloaded as f64 / t as f64) * 100.0).min(100.0));
            let mut st = self.write_status();
            st.downloaded_bytes = downloaded;
            st.download_progress = pct;
        }
        file.sync_all()?;
        drop(file);

        if asset.size > 0 && downloaded != asset.size {
            let _ = fs::remove_file(&part_path);
            return Err(anyhow!(
                "更新包大小不匹配（预期 {} 字节，实际 {} 字节）",
                asset.size,
                downloaded
            ));
        }

        let actual_sha = hex_lower(&hasher.finalize());
        let verified = if let Some(ref expected) = asset.sha256 {
            if actual_sha != *expected {
                let _ = fs::remove_file(&part_path);
                return Err(anyhow!(
                    "更新包 SHA-256 完整性校验失败，已删除损坏文件（预期 {}…，实际 {}…）",
                    &expected[..expected.len().min(12)],
                    &actual_sha[..actual_sha.len().min(12)]
                ));
            }
            true
        } else {
            false
        };

        if final_path.exists() {
            let _ = fs::remove_file(&final_path);
        }
        fs::rename(&part_path, &final_path)?;

        let mut st = self.write_status();
        st.state = "downloaded".to_string();
        st.downloaded = true;
        st.downloaded_bytes = downloaded;
        st.total_bytes = Some(downloaded);
        st.download_progress = Some(100.0);
        st.sha256_verified = verified;
        st.package_path = Some(final_path);
        st.reason = Some(if verified {
            "更新包下载完成且 SHA-256 校验通过，点击「安装并重启」即可完成升级。".to_string()
        } else {
            "更新包已下载完成，点击「安装并重启」即可完成升级。".to_string()
        });
        Ok(st.clone())
    }

    pub(crate) fn install(&self) -> Result<UpdateStatus> {
        let _guard = self.acquire_operation_lock()?;

        let (package_path, asset, version) = {
            let mut st = self.write_status();
            let pkg = st
                .package_path
                .clone()
                .filter(|p| p.is_file())
                .ok_or_else(|| anyhow!("请先下载更新包后再执行安装"))?;
            let asset = st
                .asset
                .clone()
                .ok_or_else(|| anyhow!("更新资产信息缺失"))?;
            let ver = st
                .latest_version
                .clone()
                .ok_or_else(|| anyhow!("更新版本号缺失"))?;
            check_auto_install_eligibility(asset.install_kind).map_err(|m| anyhow!("{m}"))?;
            st.state = "installing".to_string();
            st.error = None;
            (pkg, asset, ver)
        };

        let res = self.install_inner(&package_path, &asset, &version);
        match res {
            Ok(st) => Ok(st),
            Err(err) => {
                let mut st = self.write_status();
                st.state = "error".to_string();
                st.error = Some(err.to_string());
                Err(err)
            }
        }
    }

    fn install_inner(
        &self,
        package_path: &Path,
        asset: &ReleaseAssetInfo,
        version: &str,
    ) -> Result<UpdateStatus> {
        if let Some(ref expected) = asset.sha256 {
            let actual = sha256_file(package_path)?;
            if actual != *expected {
                return Err(anyhow!("安装前再次校验 SHA-256 失败，请重新下载更新包"));
            }
        }

        #[cfg(target_os = "windows")]
        {
            if asset.install_kind == InstallKind::NsisInstaller {
                use std::os::windows::process::CommandExt;
                Command::new(package_path)
                    .creation_flags(DETACHED_PROCESS)
                    .spawn()
                    .map_err(|e| anyhow!("启动安装程序失败：{e}"))?;
            } else {
                let target_exe = std::env::current_exe()?;
                let work_dir = package_path
                    .parent()
                    .ok_or_else(|| anyhow!("更新目录无效"))?;
                launch_windows_self_replace_helper(package_path, &target_exe, work_dir)?;
            }

            let mut st = self.write_status();
            st.state = "restarting".to_string();
            st.restart_required = true;
            st.can_install = false;
            st.reason = Some(format!(
                "正在应用 v{version} 更新并重启应用，本地数据库与配置完整保留…"
            ));
            Ok(st.clone())
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = (self, package_path, version);
            Err(anyhow!(
                "当前操作系统请通过 Release 页面手动完成更新安装"
            ))
        }
    }
}

#[cfg(target_os = "windows")]
fn launch_windows_self_replace_helper(
    source_exe: &Path,
    target_exe: &Path,
    work_dir: &Path,
) -> Result<()> {
    use std::os::windows::process::CommandExt;

    let helper_exe = work_dir.join("home-viewer-updater.exe");
    fs::copy(target_exe, &helper_exe)?;

    let started_file = work_dir.join("apply-update.started");
    let log_file = work_dir.join("apply-update.log");
    let _ = fs::remove_file(&started_file);

    let mut cmd = Command::new(&helper_exe);
    cmd.current_dir(work_dir)
        .arg("--apply-update")
        .arg("--pid")
        .arg(std::process::id().to_string())
        .arg("--source")
        .arg(source_exe)
        .arg("--target")
        .arg(target_exe)
        .arg("--started")
        .arg(&started_file)
        .arg("--log")
        .arg(&log_file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);

    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow!("启动自更新辅助进程失败：{e}"))?;

    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        if started_file.is_file() {
            return Ok(());
        }
        if let Some(status) = child.try_wait()? {
            return Err(anyhow!("自更新辅助进程异常退出：{status}"));
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            return Err(anyhow!("自更新辅助进程启动超时"));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

pub fn run_apply_update_helper(
    parent_pid: u32,
    source_exe: &Path,
    target_exe: &Path,
    started_file: Option<&Path>,
    log_file: Option<&Path>,
    relaunch: bool,
) -> Result<()> {
    let write_log = |msg: &str| {
        if let Some(lf) = log_file {
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(lf) {
                let _ = writeln!(f, "[{}] {msg}", now_iso());
            }
        }
    };

    write_log(&format!(
        "updater helper started (parent_pid={parent_pid}, source={}, target={})",
        source_exe.display(),
        target_exe.display()
    ));
    if let Some(sf) = started_file {
        let _ = fs::write(sf, format!("pid={}\n", std::process::id()));
    }

    if !source_exe.is_file() {
        let err = format!("source executable missing: {}", source_exe.display());
        write_log(&err);
        return Err(anyhow!("{err}"));
    }

    let backup_exe = target_exe.with_extension("exe.bak");
    let _ = fs::remove_file(&backup_exe);

    let deadline = Instant::now() + Duration::from_secs(30);
    let mut moved_old = false;
    loop {
        if !target_exe.exists() {
            break;
        }
        match fs::rename(target_exe, &backup_exe) {
            Ok(()) => {
                moved_old = true;
                break;
            }
            Err(e) => {
                if Instant::now() >= deadline {
                    write_log(&format!("timeout waiting to replace target exe: {e}"));
                    return Err(anyhow!("等待原程序退出超时，未能替换程序文件：{e}"));
                }
                thread::sleep(Duration::from_millis(200));
            }
        }
    }

    if let Err(copy_err) = fs::copy(source_exe, target_exe) {
        write_log(&format!("copy failed ({copy_err}), attempting rollback"));
        if moved_old && backup_exe.exists() {
            let _ = fs::rename(&backup_exe, target_exe);
        }
        return Err(anyhow!("写入新版程序失败，已回滚原版本：{copy_err}"));
    }

    write_log("new executable installed successfully");
    let _ = fs::remove_file(&backup_exe);

    if relaunch {
        let mut cmd = Command::new(target_exe);
        if let Some(parent) = target_exe.parent() {
            cmd.current_dir(parent);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(DETACHED_PROCESS);
        }
        match cmd.spawn() {
            Ok(_) => write_log("relaunched updated application"),
            Err(e) => write_log(&format!("relaunch failed: {e}")),
        }
    }
    Ok(())
}

pub fn detect_platform() -> String {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "windows-x64".to_string(),
        ("macos", "aarch64") => "macos-arm64".to_string(),
        ("macos", "x86_64") => "macos-x64".to_string(),
        ("linux", "x86_64") => "linux-x64".to_string(),
        (os, arch) => format!("{os}-{arch}"),
    }
}

pub fn normalize_version(raw: &str) -> Result<String> {
    let trimmed = raw
        .trim()
        .strip_prefix('v')
        .or_else(|| raw.trim().strip_prefix('V'))
        .unwrap_or(raw.trim());
    parse_semver(trimmed)?;
    Ok(trimmed.to_string())
}

pub fn parse_semver(value: &str) -> Result<(u64, u64, u64)> {
    let parts: Vec<&str> = value.trim().split('.').collect();
    if parts.len() != 3
        || parts.iter().any(|p| {
            p.is_empty()
                || (p.len() > 1 && p.starts_with('0'))
                || !p.chars().all(|c| c.is_ascii_digit())
        })
    {
        return Err(anyhow!("无效的版本号格式：{value:?}"));
    }
    Ok((parts[0].parse()?, parts[1].parse()?, parts[2].parse()?))
}

pub fn parse_sha256sums(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(fname) = parts.next() else {
            continue;
        };
        let hash_l = hash.to_lowercase();
        let fname_clean = fname.trim_start_matches('*');
        if hash_l.len() == 64 && hash_l.chars().all(|c| c.is_ascii_hexdigit()) {
            map.insert(fname_clean.to_string(), hash_l);
        }
    }
    map
}

fn select_platform_asset(
    assets: &[Value],
    platform: &str,
    allow_untrusted: bool,
) -> Option<ReleaseAssetInfo> {
    let find_matching = |pred: &dyn Fn(&str) -> bool, kind: InstallKind| -> Option<ReleaseAssetInfo> {
        for a in assets {
            let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
            let url = a
                .get("browser_download_url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let size = a.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
            if name.is_empty() || url.is_empty() {
                continue;
            }
            if !allow_untrusted && !url.starts_with(TRUSTED_DOWNLOAD_PREFIX) {
                continue;
            }
            if pred(&name.to_lowercase()) {
                return Some(ReleaseAssetInfo {
                    name: name.to_string(),
                    url: url.to_string(),
                    size,
                    sha256: None,
                    install_kind: kind,
                });
            }
        }
        None
    };

    match platform {
        "windows-x64" => find_matching(
            &|n| n.ends_with("windows-x64-portable.exe"),
            InstallKind::PortableExe,
        )
        .or_else(|| {
            find_matching(
                &|n| n.ends_with("windows-x64-setup.exe"),
                InstallKind::NsisInstaller,
            )
        })
        .or_else(|| find_matching(&|n| n.ends_with("windows-x64.msi"), InstallKind::Manual)),
        "macos-arm64" => {
            find_matching(&|n| n.ends_with("macos-arm64.app.tar.gz"), InstallKind::Manual)
                .or_else(|| find_matching(&|n| n.ends_with("macos-arm64.dmg"), InstallKind::Manual))
        }
        "macos-x64" => find_matching(&|n| n.ends_with("macos-x64.app.tar.gz"), InstallKind::Manual)
            .or_else(|| find_matching(&|n| n.ends_with("macos-x64.dmg"), InstallKind::Manual)),
        _ => None,
    }
}

fn check_auto_install_eligibility(install_kind: InstallKind) -> std::result::Result<(), String> {
    if install_kind == InstallKind::Manual {
        return Err("当前平台请前往 GitHub Release 页面下载新版安装包手动覆盖。".to_string());
    }
    if cfg!(debug_assertions) {
        return Err("开发调试构建支持检查与下载验证，但不自动替换源码构建目录中的程序；请使用正式版执行一键安装。".to_string());
    }
    #[cfg(target_os = "windows")]
    {
        if matches!(
            install_kind,
            InstallKind::PortableExe | InstallKind::NsisInstaller
        ) {
            return Ok(());
        }
    }
    Err("当前平台暂不支持一键自动替换，请前往 Release 页面手动下载更新。".to_string())
}

fn read_bounded(mut resp: reqwest::blocking::Response, limit: usize) -> Result<Vec<u8>> {
    if resp.content_length().is_some_and(|n| n > limit as u64) {
        return Err(anyhow!("远端响应体积超出限制"));
    }
    let mut out = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        let n = resp.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if out.len() + n > limit {
            return Err(anyhow!("远端响应体积超出限制"));
        }
        out.extend_from_slice(&buf[..n]);
    }
    Ok(out)
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_lower(&hasher.finalize()))
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}
