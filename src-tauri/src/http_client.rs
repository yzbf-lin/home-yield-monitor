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
pub struct BlockedReason {
    message: String,
    beike_verification_page: Option<String>,
}

impl BlockedReason {
    pub(crate) fn as_str(&self) -> &str {
        &self.message
    }
}

impl From<String> for BlockedReason {
    fn from(message: String) -> Self {
        Self {
            message,
            beike_verification_page: None,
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
    AuthRequired(String),
    Other(String),
}

impl HttpError {
    pub(crate) fn beike_captcha(original_url: &str) -> Self {
        Self::Blocked(BlockedReason {
            message: "贝壳要求人工安全验证".into(),
            beike_verification_page: safe_beike_listing_url(original_url),
        })
    }

    pub fn beike_verification_page(&self) -> Option<&str> {
        match self {
            Self::Blocked(reason) => reason.beike_verification_page.as_deref(),
            _ => None,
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

fn is_beike_host(host: &str) -> bool {
    host == "ke.com" || host.ends_with(".ke.com")
}

fn is_beike_https(url: &Url) -> bool {
    url.scheme() == "https" && url.host_str().is_some_and(is_beike_host)
}

// Inspect the original authority and path before URL parsing normalizes away
// explicit ports, empty userinfo, backslashes or dot segments.
fn https_parts(raw: &str) -> Option<(&str, &str)> {
    if raw
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return None;
    }
    let (scheme, rest) = raw.split_once("://")?;
    let (host, path) = rest.split(['?', '#']).next()?.split_once('/')?;
    if !scheme.eq_ignore_ascii_case("https")
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return None;
    }
    Some((host, path))
}

pub(crate) fn safe_beike_listing_url(raw: &str) -> Option<String> {
    let (host, path) = https_parts(raw)?;
    let host = host.to_ascii_lowercase();
    let (channel, tail) = path.split_once('/')?;
    let city = match channel {
        "ershoufang" | "xiaoqu" => host.strip_suffix(".ke.com")?,
        "zufang" => host.strip_suffix(".zu.ke.com")?,
        _ => return None,
    };
    if !crate::cities::is_beike_city_code(city) || path.contains("//") {
        return None;
    }
    for segment in tail.split('/').filter(|s| !s.is_empty()) {
        // No query delimiters or double encoding in a listing path. Percent-
        // encoded UTF-8 search terms are valid and retained in the output.
        if segment.contains(['&', '=']) {
            return None;
        }
        let (decoded, _) = url::form_urlencoded::parse(segment.as_bytes()).next()?;
        let stem = decoded.strip_suffix(".html").unwrap_or(&decoded);
        if stem.is_empty()
            || !stem
                .chars()
                .all(|c| c.is_alphanumeric() || "-_~ ·()（）".contains(c))
        {
            return None;
        }
    }
    let mut url = Url::parse(raw).ok()?;
    url.set_query(None);
    url.set_fragment(None);
    Some(url.into())
}

fn official_beike_captcha(raw: &str) -> bool {
    https_parts(raw).is_some_and(|(host, path)| {
        host.eq_ignore_ascii_case("hip.ke.com") && matches!(path, "captcha" | "captcha/")
    })
}

fn legacy_beike_captcha_target(error: &str) -> Option<&str> {
    let details = error
        .strip_prefix("SourceBlocked: Source gated by anti-bot/CAPTCHA/rate-limit (status=")?;
    let details = details.strip_suffix(')').unwrap_or(details);
    let (status, target) = details.split_once(", url=")?;
    if !(100..=599).contains(&status.parse::<u16>().ok()?) || !official_beike_captcha(target) {
        return None;
    }
    Some(target)
}

pub(crate) fn is_legacy_beike_captcha(error: &str) -> bool {
    legacy_beike_captcha_target(error).is_some()
}

pub(crate) fn legacy_beike_verification_page(error: &str) -> Option<String> {
    // Old alerts may truncate the query. Redact those too, but never infer a
    // link from an incomplete error.
    if !error.ends_with(')') {
        return None;
    }
    let redirect = Url::parse(legacy_beike_captcha_target(error)?).ok()?;
    let mut locations = redirect
        .query_pairs()
        .filter(|(name, _)| name == "location");
    let (_, location) = locations.next()?;
    if locations.next().is_some() {
        return None;
    }
    safe_beike_listing_url(&location)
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

fn check_response_gate(
    original: &str,
    target: &str,
    status: u16,
    beike: bool,
) -> Result<(), HttpError> {
    // The challenge query may carry private, short-lived data. Never copy it
    // into telemetry; the original public page is sufficient for a human.
    if official_beike_captcha(target) {
        return Err(HttpError::beike_captcha(original));
    }
    let lower = target.to_ascii_lowercase();
    let display_url = if beike {
        target.split(['?', '#']).next().unwrap_or("")
    } else {
        target
    };
    if LOGIN_URL_MARKERS.iter().any(|m| lower.contains(m)) {
        return Err(HttpError::AuthRequired(format!(
            "平台需要有效登录 Cookie 或登录态已失效 (url={display_url})"
        )));
    }
    if status == 429 || status == 521 || BLOCK_URL_MARKERS.iter().any(|m| lower.contains(m)) {
        return Err(HttpError::Blocked(
            format!(
                "Source gated by anti-bot/CAPTCHA/rate-limit (status={status}, url={display_url})"
            )
            .into(),
        ));
    }
    if beike {
        check_beike_status(status)?;
    }
    Ok(())
}

fn verification_redirect(original: &str, location: Option<&str>, status: u16) -> HttpError {
    let target = Url::parse(original)
        .ok()
        .and_then(|base| base.join(location?).ok());
    if let Some(url) = target {
        if https_parts(url.as_str()).is_some_and(|(host, _)| {
            matches!(
                host,
                "clogin.ke.com"
                    | "hip.ke.com"
                    | "clogin.lianjia.com"
                    | "hip.lianjia.com"
                    | "captcha.lianjia.com"
            )
        }) {
            if let Err(gate) = check_response_gate(original, url.as_str(), status, true) {
                return gate;
            }
        }
    }
    HttpError::Other(format!("贝壳未直接返回待复核的列表页 (HTTP {status})"))
}

fn inline_beike_captcha(target: &str, body: &str) -> bool {
    if !(body.contains("请完成安全验证") || body.contains("请完成人机验证"))
        || safe_beike_listing_url(target).is_none()
    {
        return false;
    }
    let doc = scraper::Html::parse_document(body);
    let title = scraper::Selector::parse("head > title").expect("valid title selector");
    let verification_title = doc.select(&title).next().is_some_and(|el| {
        matches!(
            el.text().collect::<String>().trim(),
            "安全验证" | "人机验证" | "贝壳安全验证"
        )
    });
    verification_title && doc.root_element().descendants().any(|node| {
        node.value().as_text().is_some_and(|text| {
            (text.contains("请完成安全验证") || text.contains("请完成人机验证"))
                && !node.ancestors().filter_map(scraper::ElementRef::wrap).any(|el| {
                    matches!(el.value().name(), "script" | "style" | "head" | "template" | "noscript")
                        || el.value().attr("hidden").is_some()
                })
        })
    })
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
        let mut state = self.0.write().unwrap_or_else(|e| e.into_inner());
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
        let state = self.0.read().unwrap_or_else(|e| e.into_inner());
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
    single_get_client: OnceLock<Client>,
}

impl BeikeSession {
    fn new(header: &str) -> Self {
        Self {
            cookies: Arc::new(BeikeCookieProvider::new(header)),
            client: OnceLock::new(),
            single_get_client: OnceLock::new(),
        }
    }

    fn builder(&self, single_get: bool) -> reqwest::blocking::ClientBuilder {
        let builder = Client::builder()
            .timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
            .cookie_provider(self.cookies.clone());
        if single_get {
            builder
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
        } else {
            builder
        }
    }

    fn client(&self, single_get: bool) -> Client {
        let slot = if single_get {
            &self.single_get_client
        } else {
            &self.client
        };
        slot.get_or_init(|| {
            self.builder(single_get)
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
    max_retries: usize,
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

        Self {
            client,
            default_delay: Duration::from_millis(REQUEST_DELAY_MS.max(450)),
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
        let mut guard = self.sessions.write().unwrap_or_else(|e| e.into_inner());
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
        let mut guard = self.sessions.write().unwrap_or_else(|e| e.into_inner());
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
        let guard = self.sessions.read().unwrap_or_else(|e| e.into_inner());
        guard
            .configured
            .get(platform_id)
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
    }

    pub fn platform_cookie_meta(&self, platform_id: &str) -> (bool, String, usize) {
        let guard = self.sessions.read().unwrap_or_else(|e| e.into_inner());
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
        self.sessions
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .configured
            .get(key)
            .cloned()
    }

    fn host_base_delay(&self, host: &str) -> Duration {
        match host {
            "m.fang.com" => return Duration::from_millis(500),
            "zu.fang.com" => return Duration::from_millis(2400),
            "m.5i5j.com" => return Duration::from_millis(750),
            _ => {}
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
        let mut gates = self.host_gates.lock().unwrap_or_else(|e| e.into_inner());
        let gate = gates
            .entry(gate_key)
            .or_insert_with(|| Arc::new(Mutex::new(None)))
            .clone();
        (host, gate)
    }

    fn decode_body(bytes: &[u8], content_type: &str) -> String {
        let ct_low = content_type.to_lowercase();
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
        self.get_with_policy(url, mobile, false)
    }

    pub(crate) fn verify_beike_page_once(&self, url: &str) -> Result<HttpResponse, HttpError> {
        if safe_beike_listing_url(url).as_deref() != Some(url) {
            return Err(HttpError::Other("待复核的贝壳地址无效".into()));
        }
        self.get_with_policy(url, false, true)
    }

    fn get_with_policy(
        &self,
        url: &str,
        mobile: bool,
        single_get: bool,
    ) -> Result<HttpResponse, HttpError> {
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
        let max_attempts = if single_get { 1 } else { self.max_retries };
        for attempt in 1..=max_attempts {
            let req_res = {
                let mut last_ts = gate.lock().unwrap_or_else(|e| e.into_inner());
                let spacing = self.jittered_delay(base_delay);
                if let Some(prev) = *last_ts {
                    let elapsed = prev.elapsed();
                    if let Some(need) = spacing.checked_sub(elapsed) {
                        thread::sleep(need);
                    }
                }
                let client = if beike || single_get {
                    self.sessions
                        .read()
                        .unwrap_or_else(|e| e.into_inner())
                        .beike
                        .client(single_get)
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
                    if single_get && resp.status().is_redirection() {
                        let location = resp
                            .headers()
                            .get(reqwest::header::LOCATION)
                            .and_then(|v| v.to_str().ok());
                        return Err(verification_redirect(url, location, status));
                    }
                    check_response_gate(url, &final_url, status, beike)?;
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
                                let text = Self::decode_body(&bytes, &ct);
                                if single_get && inline_beike_captcha(&final_url, &text) {
                                    return Err(HttpError::beike_captcha(url));
                                }
                                if text.len() < 12000 {
                                    let low_body = text.to_lowercase();
                                    if BLOCK_BODY_MARKERS.iter().any(|m| low_body.contains(m)) {
                                        if beike && !single_get && inline_beike_captcha(&final_url, &text) {
                                            return Err(HttpError::beike_captcha(url));
                                        }
                                        let display_url = if beike { url } else { &final_url };
                                        return Err(HttpError::Blocked(format!(
                                            "Source returned anti-bot/CAPTCHA interstitial (status={status}, url={display_url})"
                                        ).into()));
                                    }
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
            if attempt < max_attempts {
                let backoff_ms = (800 * (1u64 << (attempt - 1))).min(4000);
                thread::sleep(Duration::from_millis(backoff_ms));
            }
        }
        Err(HttpError::Other(format!(
            "Failed GET {url} after {} attempts: {last_err}",
            max_attempts
        )))
    }
}

impl Default for PoliteHttpClient {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_shot_transport_issues_one_get_on_redirect_or_server_error() {
        for status in [302, 503] {
            let server = tiny_http::Server::http(("127.0.0.1", 0)).unwrap();
            let addr = server.server_addr().to_ip().unwrap();
            let http = PoliteHttpClient::new();
            let local_url = format!("http://{addr}/ershoufang/");
            {
                let session = http.sessions.read().unwrap();
                let client = session
                    .beike
                    .builder(true)
                    .no_proxy()
                    .timeout(Duration::from_secs(2))
                    .build()
                    .unwrap();
                session.beike.single_get_client.set(client).unwrap();
            }
            let result = thread::scope(|scope| {
                let call = scope.spawn(|| http.get_with_policy(&local_url, false, true));
                let request = server
                    .recv_timeout(Duration::from_secs(3))
                    .unwrap()
                    .unwrap();
                assert_eq!(request.url(), "/ershoufang/");
                assert_eq!(request.method(), &tiny_http::Method::Get);
                let location = tiny_http::Header::from_bytes("Location", "/elsewhere/").unwrap();
                let response = tiny_http::Response::empty(status).with_header(location);
                request.respond(response).unwrap();
                let result = call.join().unwrap();
                assert!(server.try_recv().unwrap().is_none());
                result
            });
            assert!(matches!(result, Err(HttpError::Other(_))));
        }
    }

    #[test]
    fn single_verification_get_classifies_location_without_following_it() {
        let original = "https://fz.zu.ke.com/zufang/rt200600000001/";
        let captcha = verification_redirect(
            original,
            Some("https://hip.ke.com/captcha?ext=private"),
            302,
        );
        assert_eq!(captcha.beike_verification_page(), Some(original));
        assert!(!captcha.to_string().contains("private"));
        assert!(matches!(
            verification_redirect(original, Some("//clogin.ke.com/login"), 302),
            HttpError::AuthRequired(_)
        ));
        for target in [
            None,
            Some("/zufang/other/"),
            Some("https://bj.zu.ke.com/zufang/"),
            Some("https://example.org/?next=hip.ke.com/captcha"),
            Some("http://hip.ke.com/captcha"),
        ] {
            assert!(matches!(
                verification_redirect(original, target, 302),
                HttpError::Other(_)
            ));
        }
    }

    #[test]
    fn manual_verification_links_only_point_to_public_city_pages() {
        let sale = "https://fz.ke.com/ershoufang/pg2rs%E7%A6%8F%E5%B7%9E/";
        assert_eq!(
            safe_beike_listing_url(&format!("{sale}?token=private#info")).as_deref(),
            Some(sale)
        );
        for page in [
            "https://fz.zu.ke.com/zufang/FZ123.html",
            "https://bj.ke.com/xiaoqu/",
        ] {
            assert_eq!(safe_beike_listing_url(page).as_deref(), Some(page));
        }
        for invalid in [
            "http://fz.ke.com/ershoufang/",
            "https://evil@fz.ke.com/ershoufang/",
            "https://@fz.ke.com/ershoufang/",
            "https://fz.ke.com:443/ershoufang/",
            "https://fz.ke.com:444/ershoufang/",
            "https://fz.ke.com.invalid/ershoufang/",
            "https://hip.ke.com/ershoufang/",
            "https://fz.ke.com/api/headerSearch",
            "https://fz.ke.com/zufang/",
            "https://fz.zu.ke.com/ershoufang/",
            "https://fz.ke.com/ershoufang/%2e%2e/api",
            "https://fz.ke.com/ershoufang/rsabc.../",
            "https://fz.ke.com/ershoufang/rs%E2%80%A6/",
            "https://fz.ke.com/ershoufang/%252fapi",
            "https://fz.ke.com/ershoufang/x%5cy/",
            "https://fz.ke.com/ershoufang/%00abc",
            "https://fz.ke.com/ershoufang/%2Fapi",
            "https://fz.ke.com/ershoufang/%E7%AA",
        ] {
            assert_eq!(safe_beike_listing_url(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn official_captcha_carries_public_origin_without_redirect_secrets() {
        let page = "https://fz.ke.com/ershoufang/c123/";
        let captcha = "https://hip.ke.com/captcha?location=https%3A%2F%2Ffz.ke.com%2Fershoufang%2Fc123%2F&ext=private";
        let error =
            check_response_gate(&format!("{page}?hidden=yes"), captcha, 200, true).unwrap_err();
        assert_eq!(error.beike_verification_page(), Some(page));
        assert_eq!(error.to_string(), "SourceBlocked: 贝壳要求人工安全验证");
        assert!(!format!("{error:?}").contains("private"));
        let api = check_response_gate("https://fz.ke.com/api/headerSearch", captcha, 200, true)
            .unwrap_err();
        assert!(api.beike_verification_page().is_none());
        for (status, target) in [
            (429, page),
            (403, page),
            (521, page),
            (200, "https://hip.ke.com.invalid/captcha"),
            (200, "https://hip.ke.com/other"),
            (200, "https://example.com/?hint=hip.ke.com/captcha"),
        ] {
            assert!(check_response_gate(page, target, status, true)
                .unwrap_err()
                .beike_verification_page()
                .is_none());
        }
        let legacy = |target: &str| {
            format!("SourceBlocked: Source gated by anti-bot/CAPTCHA/rate-limit (status=200, url={target})")
        };
        assert_eq!(
            legacy_beike_verification_page(&legacy(captcha)).as_deref(),
            Some(page)
        );
        assert!(legacy_beike_verification_page(legacy(captcha).trim_end_matches(')')).is_none());
        let truncated = format!("{}…", legacy(captcha).trim_end_matches(')'));
        assert!(is_legacy_beike_captcha(&truncated));
        assert!(legacy_beike_verification_page(&truncated).is_none());
        assert!(!is_legacy_beike_captcha(&legacy("https://hip.ke.com.invalid/captcha?ext=test")));
        for target in [
            "https://hip.ke.com/captcha?ext=https%3A%2F%2Ffz.ke.com%2Fershoufang%2F",
            "https://hip.ke.com.invalid/captcha?location=https://fz.ke.com/ershoufang/",
            "https://hip.ke.com/captcha?location=https://fz.ke.com/api/headerSearch",
            "https://hip.ke.com/captcha?location=https://fz.ke.com/ershoufang/…",
            "https://hip.ke.com/captcha?location=https://fz.ke.com/ershoufang/&location=https://evil.com/",
        ] {
            assert!(legacy_beike_verification_page(&legacy(target)).is_none());
        }
    }

    #[test]
    fn only_explicit_verification_html_on_a_public_page_offers_a_link() {
        let html = "<title>安全验证</title><body>请完成安全验证</body>";
        let page = "https://fz.ke.com/xiaoqu/rsabc/";
        assert!(inline_beike_captcha(page, html));
        assert!(!inline_beike_captcha(page, "<title>安全验证</title><script>let label='请完成安全验证'</script>"));
        assert!(!inline_beike_captcha(
            page,
            "<title>房源信息</title><body>请完成安全验证</body>"
        ));
        assert!(!inline_beike_captcha(
            page,
            "<title>安全验证</title><body>访问受限</body>"
        ));
        assert!(!inline_beike_captcha(
            "https://fz.ke.com/api/headerSearch",
            html
        ));
    }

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
