use crate::config::{DESKTOP_UA, HTTP_TIMEOUT_SECS, MAX_RETRIES, MOBILE_UA, REQUEST_DELAY_MS};
use encoding_rs::{Encoding, GBK, UTF_8};
use reqwest::blocking::Client;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, ACCEPT_LANGUAGE, COOKIE, USER_AGENT};
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use url::Url;

const BLOCK_URL_MARKERS: &[&str] = &[
    "captcha",
    "verifycode",
    "antibot",
    "/challenge",
    "esfcommon-captcha",
    "authcode",
    "check.3g.fang.com",
    "/check.html",
    "checkyzm",
    "antispam",
    "callback=shield",
    "verify.anjuke.com",
    "verify.58.com",
    "captcha.lianjia.com",
    "hip.ke.com",
    "hip.lianjia.com",
];

const LOGIN_URL_MARKERS: &[&str] = &[
    "clogin.ke.com",
    "clogin.lianjia.com",
    "passport.58.com/login",
    "/my/checklogin",
    "/user/checklogin",
    "m.m.58.com/login",
];

const BLOCK_BODY_MARKERS: &[&str] = &[
    "<title>captcha</title>",
    "esfcommon-captcha",
    "geetest",
    "xxzlgatewayurl",
    "callback.58.com/antibot",
    "人机验证",
    "请完成安全验证",
    "滑动验证",
    "访问受限",
];

#[derive(Debug)]
pub struct BlockedReason {
    message: String,
    verification_url: Option<String>,
    local_gate: bool,
}

impl BlockedReason {
    pub(crate) fn with_verification_url(
        message: impl Into<String>,
        verification_url: Option<String>,
    ) -> Self {
        Self {
            message: message.into(),
            verification_url,
            local_gate: false,
        }
    }

    pub(crate) fn local_gate(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            verification_url: None,
            local_gate: true,
        }
    }

    pub fn as_str(&self) -> &str {
        &self.message
    }

    pub(crate) fn is_local_gate(&self) -> bool {
        self.local_gate
    }

    pub fn verification_url(&self) -> Option<&str> {
        self.verification_url.as_deref()
    }
}

impl From<String> for BlockedReason {
    fn from(message: String) -> Self {
        Self {
            message,
            verification_url: None,
            local_gate: false,
        }
    }
}

impl From<&str> for BlockedReason {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

impl fmt::Display for BlockedReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug)]
pub enum HttpError {
    Blocked(BlockedReason),
    AuthRequired(BlockedReason),
    Other(String),
}

impl HttpError {
    pub fn verification_url(&self) -> Option<&str> {
        match self {
            Self::Blocked(reason) => reason.verification_url(),
            _ => None,
        }
    }

    pub(crate) fn is_local_gate(&self) -> bool {
        match self {
            Self::Blocked(reason) | Self::AuthRequired(reason) => reason.is_local_gate(),
            Self::Other(_) => false,
        }
    }
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HttpError::Blocked(s) => write!(f, "SourceBlocked: {s}"),
            HttpError::AuthRequired(s) => write!(f, "AuthRequired: {s}"),
            HttpError::Other(s) => write!(f, "{s}"),
        }
    }
}

impl std::error::Error for HttpError {}

pub struct HttpResponse {
    pub status: u16,
    pub text: String,
}

pub(crate) fn format_cookie_meta(cookie: Option<&str>) -> (bool, String, usize) {
    match cookie {
        Some(s) if !s.trim().is_empty() => {
            let len = s.len();
            let chars: Vec<char> = s.chars().collect();
            let preview = if chars.len() <= 16 {
                format!("{}***", chars.iter().take(4).collect::<String>())
            } else {
                let head: String = chars.iter().take(10).collect();
                let tail: String = chars[chars.len().saturating_sub(6)..].iter().collect();
                format!("{head}…{tail}")
            };
            (true, preview, len)
        }
        _ => (false, String::new(), 0),
    }
}

pub struct PoliteHttpClient {
    client: Client,
    default_delay: Duration,
    max_retries: usize,
    host_gates: Mutex<HashMap<String, Arc<Mutex<Option<Instant>>>>>,
    cookies: RwLock<HashMap<String, String>>,
    jitter_seq: AtomicU64,
}

impl PoliteHttpClient {
    pub fn new() -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
            .cookie_store(true)
            .build()
            .expect("failed to build reqwest client");

        Self {
            client,
            default_delay: Duration::from_millis(REQUEST_DELAY_MS.max(450)),
            max_retries: MAX_RETRIES,
            host_gates: Mutex::new(HashMap::new()),
            cookies: RwLock::new(HashMap::new()),
            jitter_seq: AtomicU64::new(1),
        }
    }

    pub(crate) fn set_platform_cookie(&self, platform_id: &str, cookie: &str) {
        let cleaned = cookie.replace(['\r', '\n'], " ").trim().to_string();
        let mut guard = self.cookies.write().unwrap_or_else(|e| e.into_inner());
        if cleaned.is_empty() {
            guard.remove(platform_id);
        } else {
            guard.insert(platform_id.to_string(), cleaned);
        }
    }

    pub(crate) fn load_platform_cookies(&self, map: &HashMap<String, String>) {
        let mut guard = self.cookies.write().unwrap_or_else(|e| e.into_inner());
        guard.clear();
        for (k, v) in map {
            let cleaned = v.replace(['\r', '\n'], " ").trim().to_string();
            if !cleaned.is_empty() {
                guard.insert(k.clone(), cleaned);
            }
        }
    }

    pub(crate) fn has_platform_cookie(&self, platform_id: &str) -> bool {
        let guard = self.cookies.read().unwrap_or_else(|e| e.into_inner());
        guard
            .get(platform_id)
            .is_some_and(|s| !s.trim().is_empty())
    }

    pub(crate) fn platform_cookie_meta(&self, platform_id: &str) -> (bool, String, usize) {
        let guard = self.cookies.read().unwrap_or_else(|e| e.into_inner());
        format_cookie_meta(guard.get(platform_id).map(String::as_str))
    }

    pub(crate) fn cookie_for_host(&self, host: &str) -> Option<String> {
        let key = if host.ends_with(".xflapp.com") || host == "xflapp.com" {
            "xingfuli"
        } else if host.ends_with(".anjuke.com") || host == "anjuke.com" {
            "anjuke"
        } else if host.ends_with(".58.com") || host == "58.com" {
            "wuba"
        } else if host.ends_with(".fang.com") || host == "fang.com" {
            "fang"
        } else {
            return None;
        };
        self.cookies
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .cloned()
    }

    pub(crate) fn url_host(url_str: &str) -> String {
        Url::parse(url_str)
            .ok()
            .and_then(|u| u.host_str().map(str::to_lowercase))
            .unwrap_or_default()
    }

    fn host_base_delay(&self, host: &str) -> Duration {
        match host {
            "geo.datav.aliyun.com" => return Duration::from_millis(120),
            "nominatim.openstreetmap.org" => return Duration::from_millis(1100),
            "m.fang.com" => return Duration::from_millis(500),
            "zu.fang.com" => return Duration::from_millis(2400),
            "m.5i5j.com" => return Duration::from_millis(750),
            _ => {}
        }
        if host.ends_with(".917fc.com") || host == "917fc.com" {
            return Duration::from_millis(1350);
        }
        if host == "ke.com" || host.ends_with(".ke.com") {
            return Duration::from_millis(1600);
        }
        if host.ends_with(".lianjia.com") {
            return Duration::from_millis(500);
        }
        if host.ends_with(".xflapp.com") || host == "xflapp.com" {
            return Duration::from_millis(900);
        }
        if host.ends_with(".anjuke.com") || host.ends_with(".58.com") {
            return Duration::from_millis(3800);
        }
        self.default_delay
    }

    fn host_gate_key(host: &str) -> String {
        // 58.com and anjuke.com share 58 Group's callback.58.com rate-limit backend ->
        // serialize both under one shared pacing gate so they never collide.
        if host.ends_with(".anjuke.com")
            || host == "anjuke.com"
            || host.ends_with(".58.com")
            || host == "58.com"
        {
            "__58_anjuke_group__".to_string()
        } else if host == "ke.com" || host.ends_with(".ke.com") {
            "__ke_group__".to_string()
        } else {
            host.to_string()
        }
    }

    fn jittered_delay(&self, base: Duration) -> Duration {
        if base.is_zero() {
            return Duration::ZERO;
        }
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos() as u64)
            .unwrap_or(0);
        let seq = self.jitter_seq.fetch_add(1, Ordering::Relaxed);
        let mut x = nanos.wrapping_add(seq.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        x ^= x >> 31;
        let pct = 15 + (x % 31);
        let extra_ms = (base.as_millis() as u64 * pct) / 100;
        base + Duration::from_millis(extra_ms)
    }

    pub(crate) fn run_paced_host<T>(&self, host: &str, f: impl FnOnce() -> T) -> T {
        let gate_key = Self::host_gate_key(host);
        let base_delay = self.host_base_delay(host);
        let gate = {
            let mut gates = self.host_gates.lock().unwrap_or_else(|e| e.into_inner());
            gates
                .entry(gate_key)
                .or_insert_with(|| Arc::new(Mutex::new(None)))
                .clone()
        };
        let mut last_ts = gate.lock().unwrap_or_else(|e| e.into_inner());
        let spacing = self.jittered_delay(base_delay);
        if let Some(prev) = *last_ts {
            if let Some(need) = spacing.checked_sub(prev.elapsed()) {
                thread::sleep(need);
            }
        }
        let res = f();
        *last_ts = Some(Instant::now());
        res
    }

    pub(crate) fn build_headers(mobile: bool) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            USER_AGENT,
            HeaderValue::from_static(if mobile { MOBILE_UA } else { DESKTOP_UA }),
        );
        headers.insert(
            ACCEPT,
            HeaderValue::from_static(
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            ),
        );
        headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("zh-CN,zh;q=0.9"));
        headers
    }

    pub(crate) fn decode_body(content_type: Option<&str>, bytes: &[u8]) -> String {
        let ct_low = content_type.unwrap_or("").to_lowercase();
        if ct_low.contains("gbk") || ct_low.contains("gb2312") || ct_low.contains("gb18030") {
            let (cow, _, _) = GBK.decode(bytes);
            return cow.into_owned();
        }
        let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).to_lowercase();
        if head.contains("charset=gb2312")
            || head.contains("charset=gbk")
            || head.contains("charset=\"gb2312\"")
            || head.contains("charset=\"gbk\"")
        {
            let (cow, _, _) = GBK.decode(bytes);
            return cow.into_owned();
        }
        if let Some(pos) = ct_low.find("charset=") {
            let label = ct_low[pos + 8..]
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches('"');
            if let Some(enc) = Encoding::for_label(label.as_bytes()) {
                let (cow, _, _) = enc.decode(bytes);
                return cow.into_owned();
            }
        }
        let (cow, _, _) = UTF_8.decode(bytes);
        cow.into_owned()
    }

    pub(crate) fn check_generic_gate(
        target: &str,
        display_url: &str,
        status: u16,
    ) -> Result<(), HttpError> {
        let lower = target.to_ascii_lowercase();
        if LOGIN_URL_MARKERS.iter().any(|m| lower.contains(m)) {
            return Err(HttpError::AuthRequired(
                format!("平台需要有效登录 Cookie 或登录态已失效 (url={display_url})").into(),
            ));
        }
        if status == 429 || status == 521 || BLOCK_URL_MARKERS.iter().any(|m| lower.contains(m)) {
            return Err(HttpError::Blocked(
                format!(
                    "Source gated by anti-bot/CAPTCHA/rate-limit (status={status}, url={display_url})"
                )
                .into(),
            ));
        }
        Ok(())
    }

    pub(crate) fn has_block_body_marker(text: &str) -> bool {
        if text.len() >= 12000 {
            return false;
        }
        let low_body = text.to_lowercase();
        BLOCK_BODY_MARKERS.iter().any(|m| low_body.contains(m))
    }

    pub fn get(&self, url: &str, mobile: bool) -> Result<HttpResponse, HttpError> {
        let mut headers = Self::build_headers(mobile);
        let host = Self::url_host(url);
        if let Some(cookie_str) = self.cookie_for_host(&host) {
            if let Ok(hv) = HeaderValue::from_str(&cookie_str) {
                headers.insert(COOKIE, hv);
            }
        }
        let mut last_err = String::new();
        for attempt in 1..=self.max_retries {
            let req_res = self.run_paced_host(&host, || {
                self.client.get(url).headers(headers.clone()).send()
            });
            match req_res {
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let final_url = resp.url().to_string();
                    Self::check_generic_gate(&final_url, &final_url, status)?;
                    if status >= 500 {
                        last_err = format!("HTTP {status} for {url}");
                    } else {
                        let ct = resp
                            .headers()
                            .get(reqwest::header::CONTENT_TYPE)
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_owned);
                        match resp.bytes() {
                            Ok(bytes) => {
                                let text = Self::decode_body(ct.as_deref(), &bytes);
                                if Self::has_block_body_marker(&text) {
                                    return Err(HttpError::Blocked(
                                        format!(
                                            "Source returned anti-bot/CAPTCHA interstitial (status={status}, url={final_url})"
                                        )
                                        .into(),
                                    ));
                                }
                                return Ok(HttpResponse { status, text });
                            }
                            Err(e) => last_err = e.to_string(),
                        }
                    }
                }
                Err(e) => {
                    last_err = e.to_string();
                }
            }
            if attempt < self.max_retries {
                let backoff_ms = (800 * (1u64 << (attempt - 1))).min(4000);
                thread::sleep(Duration::from_millis(backoff_ms));
            }
        }
        Err(HttpError::Other(format!(
            "Failed GET {url} after {} attempts: {last_err}",
            self.max_retries
        )))
    }
}

impl Default for PoliteHttpClient {
    fn default() -> Self {
        Self::new()
    }
}
