use crate::config::{DESKTOP_UA, HTTP_TIMEOUT_SECS, MAX_RETRIES, MOBILE_UA, REQUEST_DELAY_MS};
use encoding_rs::{Encoding, GBK, UTF_8};
use reqwest::blocking::Client;
use reqwest::cookie::CookieStore as CookieProvider;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, ACCEPT_LANGUAGE, COOKIE, USER_AGENT};
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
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
pub enum HttpError {
    Blocked(String),
    AuthRequired(String),
    Other(String),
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
    pub final_url: String,
    pub text: String,
}

fn is_beike_host(host: &str) -> bool {
    host == "ke.com" || host.ends_with(".ke.com")
}

fn is_beike_https(url: &Url) -> bool {
    url.scheme() == "https" && url.host_str().is_some_and(is_beike_host)
}

fn check_beike_status(status: u16) -> Result<(), HttpError> {
    match status {
        401 => Err(HttpError::AuthRequired(
            "贝壳需要有效的登录会话 (HTTP 401)".into(),
        )),
        403 => Err(HttpError::Blocked("贝壳拒绝访问 (HTTP 403)".into())),
        400..=499 => Err(HttpError::Other(format!("贝壳请求失败 (HTTP {status})"))),
        _ => Ok(()),
    }
}

#[derive(Default)]
struct BeikeCookies {
    // A pasted request header has no Path or Domain attributes. Once the server
    // supplies a name, discard all bootstrap values for it and honor its scope.
    bootstrap: Vec<(String, String)>,
    received: cookie_store::CookieStore,
}

#[derive(Default)]
struct BeikeCookieProvider(RwLock<BeikeCookies>);

impl BeikeCookieProvider {
    fn new(header: &str) -> Self {
        let bootstrap = header
            .split(';')
            .filter_map(|pair| cookie_store::RawCookie::parse(pair.trim()).ok())
            .map(|c| (c.name().to_owned(), c.value().to_owned()))
            .collect();
        Self(RwLock::new(BeikeCookies {
            bootstrap,
            ..Default::default()
        }))
    }
}

impl CookieProvider for BeikeCookieProvider {
    fn set_cookies(&self, headers: &mut dyn Iterator<Item = &HeaderValue>, url: &Url) {
        if !is_beike_https(url) {
            return;
        }
        let mut state = self.0.write().unwrap();
        for value in headers.filter_map(|v| v.to_str().ok()) {
            let Ok(cookie) = cookie_store::Cookie::parse(value, url) else {
                continue;
            };
            if !cookie.domain.as_cow().as_deref().is_some_and(is_beike_host) {
                continue;
            }
            let name = cookie.name().to_owned();
            // An expired cookie without an exact stored match is still a valid
            // instruction to discard a manually configured value of that name.
            match state.received.insert(cookie.into_owned(), url) {
                Ok(_) | Err(cookie_store::CookieError::Expired) => {
                    state.bootstrap.retain(|(key, _)| key != &name);
                }
                Err(_) => {}
            }
        }
    }

    fn cookies(&self, url: &Url) -> Option<HeaderValue> {
        if !is_beike_https(url) {
            return None;
        }
        let state = self.0.read().unwrap();
        let mut cookies = state.received.matches(url);
        cookies.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        let pairs: Vec<_> = cookies
            .into_iter()
            .map(|c| c.name_value())
            .chain(
                state
                    .bootstrap
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_str())),
            )
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        if pairs.is_empty() {
            return None;
        }
        let mut header = HeaderValue::from_str(&pairs.join("; ")).ok()?;
        header.set_sensitive(true);
        Some(header)
    }
}

#[derive(Default)]
struct BeikeSession {
    cookies: Arc<BeikeCookieProvider>,
    client: OnceLock<Client>,
}

impl BeikeSession {
    fn new(header: &str) -> Self {
        Self {
            cookies: Arc::new(BeikeCookieProvider::new(header)),
            client: OnceLock::new(),
        }
    }

    fn client(&self) -> Client {
        self.client
            .get_or_init(|| {
                Client::builder()
                    .timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
                    .cookie_provider(self.cookies.clone())
                    .build()
                    .expect("failed to build Beike HTTP client")
            })
            .clone()
    }
}

#[derive(Default)]
struct PlatformSessions {
    configured: HashMap<String, String>,
    beike: BeikeSession,
}

pub struct PoliteHttpClient {
    client: Client,
    default_delay: Duration,
    host_delays: HashMap<String, Duration>,
    max_retries: usize,
    /// Per-host (or shared platform-group) mutex ensuring strictly 1 in-flight request
    /// across the entire process plus timestamp of last completion for jittered pacing.
    host_gates: Mutex<HashMap<String, Arc<Mutex<Option<Instant>>>>>,
    sessions: RwLock<PlatformSessions>,
    jitter_seq: AtomicU64,
}

impl PoliteHttpClient {
    pub fn new() -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
            .cookie_store(true)
            .build()
            .expect("failed to build reqwest client");

        let mut host_delays = HashMap::new();
        host_delays.insert("m.fang.com".to_string(), Duration::from_millis(500));
        host_delays.insert("zu.fang.com".to_string(), Duration::from_millis(2400));
        host_delays.insert("m.anjuke.com".to_string(), Duration::from_millis(3800));
        host_delays.insert("m.58.com".to_string(), Duration::from_millis(3800));
        host_delays.insert("m.5i5j.com".to_string(), Duration::from_millis(750));
        host_delays.insert("m.xflapp.com".to_string(), Duration::from_millis(900));

        Self {
            client,
            default_delay: Duration::from_millis(REQUEST_DELAY_MS.max(450)),
            host_delays,
            max_retries: MAX_RETRIES,
            host_gates: Mutex::new(HashMap::new()),
            sessions: RwLock::new(PlatformSessions::default()),
            jitter_seq: AtomicU64::new(1),
        }
    }

    pub fn set_platform_cookie(&self, platform_id: &str, cookie: &str) {
        let cleaned: String = cookie
            .replace(['\r', '\n'], " ")
            .trim()
            .to_string();
        let mut guard = self.sessions.write().unwrap();
        // Responses still in flight belong to the previous client's cookie
        // provider and cannot repopulate a cleared or replaced session.
        if platform_id == "beike" {
            guard.beike = BeikeSession::new(&cleaned);
        }
        if cleaned.is_empty() {
            guard.configured.remove(platform_id);
        } else {
            guard.configured.insert(platform_id.to_string(), cleaned);
        }
    }

    pub fn load_platform_cookies(&self, map: &HashMap<String, String>) {
        let mut guard = self.sessions.write().unwrap();
        guard.configured.clear();
        for (k, v) in map {
            let cleaned = v.replace(['\r', '\n'], " ").trim().to_string();
            if !cleaned.is_empty() {
                guard.configured.insert(k.clone(), cleaned);
            }
        }
        guard.beike = BeikeSession::new(guard.configured.get("beike").map_or("", String::as_str));
    }

    pub fn has_platform_cookie(&self, platform_id: &str) -> bool {
        let guard = self.sessions.read().unwrap();
        guard
            .configured
            .get(platform_id)
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
    }

    pub fn platform_cookie_meta(&self, platform_id: &str) -> (bool, String, usize) {
        let guard = self.sessions.read().unwrap();
        match guard.configured.get(platform_id) {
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

    fn cookie_for_host(&self, host: &str) -> Option<String> {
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
        self.sessions.read().unwrap().configured.get(key).cloned()
    }

    fn host_base_delay(&self, host: &str) -> Duration {
        if let Some(&d) = self.host_delays.get(host) {
            return d;
        }
        if host.ends_with(".917fc.com") || host == "917fc.com" {
            return Duration::from_millis(1350);
        }
        if is_beike_host(host) {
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

    /// Add non-robotic +15%..+45% randomized jitter on top of base host delay.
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
        let pct = 15 + (x % 31); // 15% .. 45%
        let extra_ms = (base.as_millis() as u64 * pct) / 100;
        base + Duration::from_millis(extra_ms)
    }

    fn host_gate_for(&self, url_str: &str) -> (String, Arc<Mutex<Option<Instant>>>) {
        let host = Url::parse(url_str)
            .ok()
            .and_then(|u| u.host_str().map(|s| s.to_lowercase()))
            .unwrap_or_default();
        // 58.com and anjuke.com share 58 Group's callback.58.com rate-limit backend ->
        // serialize both under one shared pacing gate so they never collide!
        let gate_key = if host.ends_with(".anjuke.com")
            || host == "anjuke.com"
            || host.ends_with(".58.com")
            || host == "58.com"
        {
            "__58_anjuke_group__".to_string()
        } else if is_beike_host(&host) {
            "__beike_group__".to_string()
        } else {
            host.clone()
        };
        let mut gates = self.host_gates.lock().unwrap();
        let gate = gates
            .entry(gate_key)
            .or_insert_with(|| Arc::new(Mutex::new(None)))
            .clone();
        (host, gate)
    }

    fn decode_body(bytes: &[u8], content_type: &str, force_gbk: bool) -> String {
        if force_gbk {
            let (cow, _, _) = GBK.decode(bytes);
            return cow.into_owned();
        }
        let ct_low = content_type.to_lowercase();
        if ct_low.contains("gbk") || ct_low.contains("gb2312") || ct_low.contains("gb18030") {
            let (cow, _, _) = GBK.decode(bytes);
            return cow.into_owned();
        }
        // Inspect first 4096 bytes for HTML meta charset if Content-Type omits it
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
            let label = ct_low[pos + 8..].split(';').next().unwrap_or("").trim().trim_matches('"');
            if let Some(enc) = Encoding::for_label(label.as_bytes()) {
                let (cow, _, _) = enc.decode(bytes);
                return cow.into_owned();
            }
        }
        let (cow, _, _) = UTF_8.decode(bytes);
        cow.into_owned()
    }

    pub fn get(&self, url: &str, mobile: bool) -> Result<HttpResponse, HttpError> {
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

        let (host, gate) = self.host_gate_for(url);
        let beike = is_beike_host(&host);
        if let Some(cookie_str) = self.cookie_for_host(&host) {
            if let Ok(hv) = HeaderValue::from_str(&cookie_str) {
                headers.insert(COOKIE, hv);
            }
        }
        let base_delay = self.host_base_delay(&host);
        let mut last_err = String::new();
        for attempt in 1..=self.max_retries {
            // Serialize requests per host/group (concurrency = 1) with jittered spacing
            let req_res = {
                let mut last_ts = gate.lock().unwrap();
                let spacing = self.jittered_delay(base_delay);
                if let Some(prev) = *last_ts {
                    let elapsed = prev.elapsed();
                    if let Some(need) = spacing.checked_sub(elapsed) {
                        thread::sleep(need);
                    }
                }
                let client = if beike {
                    self.sessions.read().unwrap().beike.client()
                } else {
                    self.client.clone()
                };
                let res = client.get(url).headers(headers.clone()).send();
                *last_ts = Some(Instant::now());
                res
            };

            match req_res {
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let final_url = resp.url().to_string();
                    let final_low = final_url.to_lowercase();
                    if LOGIN_URL_MARKERS.iter().any(|m| final_low.contains(m)) {
                        return Err(HttpError::AuthRequired(format!(
                            "平台需要有效登录 Cookie 或登录态已失效 (url={final_url})"
                        )));
                    }
                    if status == 429
                        || status == 521
                        || BLOCK_URL_MARKERS.iter().any(|m| final_low.contains(m))
                    {
                        return Err(HttpError::Blocked(format!(
                            "Source gated by anti-bot/CAPTCHA/rate-limit (status={status}, url={final_url})"
                        )));
                    }
                    if beike {
                        check_beike_status(status)?;
                    }
                    if status >= 500 {
                        last_err = format!("HTTP {status} for {url}");
                    } else {
                        let ct = resp
                            .headers()
                            .get(reqwest::header::CONTENT_TYPE)
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string();
                        match resp.bytes() {
                            Ok(bytes) => {
                                let text = Self::decode_body(&bytes, &ct, false);
                                // Detect inline CAPTCHA/anti-bot interstitials without bypassing
                                if text.len() < 12000 {
                                    let low_body = text.to_lowercase();
                                    if BLOCK_BODY_MARKERS.iter().any(|m| low_body.contains(m)) {
                                        return Err(HttpError::Blocked(format!(
                                            "Source returned anti-bot/CAPTCHA interstitial (status={status}, url={final_url})"
                                        )));
                                    }
                                }
                                return Ok(HttpResponse {
                                    status,
                                    final_url,
                                    text,
                                });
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

#[cfg(test)]
mod tests {
    use super::*;

    fn receive(jar: &BeikeCookieProvider, url: &str, fields: &[&str]) {
        let headers: Vec<_> = fields
            .iter()
            .map(|v| HeaderValue::from_str(v).unwrap())
            .collect();
        jar.set_cookies(&mut headers.iter(), &Url::parse(url).unwrap());
    }

    fn outgoing(jar: &BeikeCookieProvider, url: &str) -> Vec<String> {
        jar.cookies(&Url::parse(url).unwrap())
            .map(|h| h.to_str().unwrap().split("; ").map(str::to_owned).collect())
            .unwrap_or_default()
    }

    #[test]
    fn beike_server_rotation_and_deletion_retire_bootstrap_names() {
        let sale = "https://fz.ke.com/ershoufang/list";
        let rent = "https://fz.zu.ke.com/zufang/list";
        let jar = BeikeCookieProvider::new("sid=old; gone=seed; prefs=ab==");
        receive(
            &jar,
            sale,
            &["sid=wrong; Domain=lianjia.com", "gone=wrong; Domain=com"],
        );
        assert_eq!(outgoing(&jar, sale), ["sid=old", "gone=seed", "prefs=ab=="]);

        receive(
            &jar,
            sale,
            &[
                "sid=current; Path=/ershoufang; Secure; HttpOnly",
                "gone=; Max-Age=0; Path=/",
                "shared=ok; Domain=.ke.com; Path=/; Secure",
            ],
        );
        assert_eq!(
            outgoing(&jar, sale),
            ["sid=current", "shared=ok", "prefs=ab=="]
        );
        assert_eq!(outgoing(&jar, rent), ["shared=ok", "prefs=ab=="]);
        assert_eq!(
            outgoing(&jar, "https://fz.ke.com/xiaoqu"),
            ["shared=ok", "prefs=ab=="]
        );
        receive(&jar, sale, &["sid=; Path=/ershoufang; Max-Age=0"]);
        assert_eq!(outgoing(&jar, sale), ["shared=ok", "prefs=ab=="]);

        for outside in [
            "https://fz.lianjia.com/",
            "https://notke.com/",
            "http://fz.ke.com/",
        ] {
            assert!(outgoing(&jar, outside).is_empty());
            receive(&jar, outside, &["prefs=invalid; Domain=ke.com; Path=/"]);
        }
        assert_eq!(outgoing(&jar, sale), ["shared=ok", "prefs=ab=="]);
    }

    #[test]
    fn beike_guest_and_replaced_sessions_are_isolated() {
        let http = PoliteHttpClient::new();
        let current = || http.sessions.read().unwrap().beike.cookies.clone();
        let url = "https://fz.ke.com/";
        let guest = current();
        receive(&guest, url, &["guest=yes; Path=/"]);
        assert_eq!(outgoing(&current(), url), ["guest=yes"]);
        http.load_platform_cookies(&HashMap::from([(
            "beike".to_owned(),
            "sid=initial".to_owned(),
        )]));
        let initial = current();
        assert_eq!(outgoing(&initial, url), ["sid=initial"]);
        assert!(http.cookie_for_host("fz.lianjia.com").is_none());
        assert!(http.cookie_for_host("fz.ke.com").is_none());
        http.set_platform_cookie("beike", "sid=replaced");
        let replaced = current();
        receive(&initial, url, &["sid=late; Path=/"]);
        assert_eq!(outgoing(&replaced, url), ["sid=replaced"]);
        http.set_platform_cookie("beike", "");
        receive(&replaced, url, &["sid=late; Path=/"]);
        assert!(outgoing(&current(), url).is_empty());
    }

    #[test]
    fn beike_client_errors_do_not_reach_the_listing_parser() {
        assert!(matches!(
            check_beike_status(401),
            Err(HttpError::AuthRequired(_))
        ));
        assert!(matches!(
            check_beike_status(403),
            Err(HttpError::Blocked(_))
        ));
        assert!(matches!(check_beike_status(404), Err(HttpError::Other(_))));
        assert!(check_beike_status(200).is_ok());
    }
}
