use crate::cities::is_beike_city_code;
use crate::config::{HTTP_TIMEOUT_SECS, MAX_RETRIES};
use crate::http_client::{
    format_cookie_meta, BlockedReason, HttpError, HttpResponse, PoliteHttpClient,
};
use crate::parse_util::sel;
use reqwest::blocking::Client;
use reqwest::cookie::CookieStore as CookieProvider;
use reqwest::header::{HeaderName, HeaderValue};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::{Arc, OnceLock, RwLock};
use std::thread;
use std::time::Duration;
use url::Url;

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

pub(crate) fn validate_beike_cookie_header(raw: &str) -> Result<String, &'static str> {
    const INVALID: &str = "每行请填写一项“名称=值”，也可以粘贴名称和值两列。";
    const RESPONSE_SETTINGS: &str = "这是网站写给浏览器的保存说明（Set-Cookie），不能用于应用登录。";
    if raw.trim().is_empty() {
        return Ok(String::new());
    }
    let mut pairs = Vec::new();
    for line in raw.lines().map(str::trim).filter(|s| !s.is_empty()) {
        if line.get(..11).is_some_and(|s| s.eq_ignore_ascii_case("set-cookie:")) {
            return Err(RESPONSE_SETTINGS);
        }
        let line = if line.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("cookie:")) {
            &line[7..]
        } else {
            line
        };
        for item in line.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            if ["HttpOnly", "Secure", "Partitioned"].iter().any(|flag| item.eq_ignore_ascii_case(flag)) {
                return Err(RESPONSE_SETTINGS);
            }
            let (name, value) = item.split_once(['=', '\t']).ok_or(INVALID)?;
            let name = name.trim();
            let value = value.trim();
            if HeaderName::from_bytes(name.as_bytes()).is_err()
                || !value.is_ascii()
                || value.contains('\t')
                || HeaderValue::from_str(value).is_err()
            {
                return Err(INVALID);
            }
            let pair = format!("{name}={value}");
            cookie_store::RawCookie::parse(&pair).map_err(|_| INVALID)?;
            pairs.push(pair);
        }
    }
    if pairs.is_empty() {
        return Err(INVALID);
    }
    let header = pairs.join("; ");
    // Pasting only the value of Set-Cookie drops the header label but retains its attributes.
    let cookie = cookie_store::RawCookie::parse(header.as_str()).map_err(|_| INVALID)?;
    if cookie.expires().is_some()
        || cookie.max_age().is_some()
        || cookie.domain().is_some_and(|host| host.contains('.') || host.eq_ignore_ascii_case("localhost"))
        || cookie.path().is_some_and(|path| path.starts_with('/'))
        || cookie.same_site().is_some()
    {
        return Err(RESPONSE_SETTINGS);
    }
    Ok(header)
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
    if !is_beike_city_code(city) || path.contains("//") {
        return None;
    }
    for segment in tail.split('/').filter(|s| !s.is_empty()) {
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

pub(crate) fn beike_captcha_error(original_url: &str) -> HttpError {
    HttpError::Blocked(BlockedReason::with_verification_url(
        "贝壳要求人工安全验证",
        safe_beike_listing_url(original_url),
    ))
}

fn official_beike_captcha(raw: &str) -> bool {
    https_parts(raw).is_some_and(|(host, path)| {
        host.eq_ignore_ascii_case("hip.ke.com") && matches!(path, "captcha" | "captcha/")
    })
}

enum LegacyCaptchaTarget<'a> {
    Complete(&'a str),
    Truncated,
}

fn parse_legacy_beike_captcha(error: &str) -> Option<LegacyCaptchaTarget<'_>> {
    let details = error
        .strip_prefix("SourceBlocked: Source gated by anti-bot/CAPTCHA/rate-limit (status=")?;
    let (body, complete) = match details.strip_suffix(')') {
        Some(stripped) => (stripped, true),
        None => (details, false),
    };
    let (status, target) = body.split_once(", url=")?;
    if !(100..=599).contains(&status.parse::<u16>().ok()?) || !official_beike_captcha(target) {
        return None;
    }
    Some(if complete {
        LegacyCaptchaTarget::Complete(target)
    } else {
        LegacyCaptchaTarget::Truncated
    })
}

pub(crate) fn is_legacy_beike_captcha(error: &str) -> bool {
    parse_legacy_beike_captcha(error).is_some()
}

pub(crate) fn legacy_beike_verification_page(error: &str) -> Option<String> {
    let LegacyCaptchaTarget::Complete(target) = parse_legacy_beike_captcha(error)? else {
        return None;
    };
    let redirect = Url::parse(target).ok()?;
    let mut locations = redirect
        .query_pairs()
        .filter(|(name, _)| name == "location");
    let (_, location) = locations.next()?;
    if locations.next().is_some() {
        return None;
    }
    safe_beike_listing_url(&location)
}

pub(crate) fn recover_legacy_verification_page_from_metas(
    metas: &[Value],
    error_prefix: &str,
) -> Option<String> {
    let mut pages = HashSet::new();
    for meta in metas {
        for channel in ["rent_fetch", "sale_fetch"] {
            let Some(attempts) = meta[channel]["attempts"].as_array() else {
                continue;
            };
            for attempt in attempts {
                if attempt["source"] != "beike" || attempt["status"] != "blocked" {
                    continue;
                }
                let Some(error) = attempt["error"]
                    .as_str()
                    .filter(|s| s.starts_with(error_prefix))
                else {
                    continue;
                };
                if let Some(page) = legacy_beike_verification_page(error) {
                    pages.insert(page);
                }
            }
        }
    }
    if pages.len() == 1 {
        pages.into_iter().next()
    } else {
        None
    }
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

fn check_beike_response_gate(original: &str, target: &str, status: u16) -> Result<(), HttpError> {
    // The challenge query may carry private, short-lived data. Never copy it
    // into telemetry; the original public page is sufficient for a human.
    if official_beike_captcha(target) {
        return Err(beike_captcha_error(original));
    }
    let display_url = target.split(['?', '#']).next().unwrap_or("");
    PoliteHttpClient::check_generic_gate(target, display_url, status)?;
    check_beike_status(status)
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
            if let Err(gate) = check_beike_response_gate(original, url.as_str(), status) {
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
    let verification_title = doc.select(sel!("head > title")).next().is_some_and(|el| {
        matches!(
            el.text().collect::<String>().trim(),
            "安全验证" | "人机验证" | "贝壳安全验证"
        )
    });
    verification_title
        && doc.root_element().descendants().any(|node| {
            node.value().as_text().is_some_and(|text| {
                (text.contains("请完成安全验证") || text.contains("请完成人机验证"))
                    && !node.ancestors().filter_map(scraper::ElementRef::wrap).any(|el| {
                        matches!(
                            el.value().name(),
                            "script" | "style" | "head" | "template" | "noscript"
                        ) || el.value().attr("hidden").is_some()
                    })
            })
        })
}

#[derive(Default)]
struct BeikeCookies {
    unscoped_pasted: Vec<(String, String)>,
    received: cookie_store::CookieStore,
}

impl BeikeCookies {
    fn apply_server_cookie(&mut self, cookie: cookie_store::Cookie<'_>, url: &Url) {
        let name = cookie.name().to_owned();
        // An expired cookie without an exact stored match is still a valid
        // instruction to discard a manually configured value of that name.
        match self.received.insert(cookie.into_owned(), url) {
            Ok(_) | Err(cookie_store::CookieError::Expired) => {
                self.unscoped_pasted.retain(|(key, _)| key != &name);
            }
            Err(_) => {}
        }
    }
}

#[derive(Default)]
struct BeikeCookieProvider(RwLock<BeikeCookies>);

impl BeikeCookieProvider {
    fn new(header: &str) -> Self {
        let unscoped_pasted = header
            .split(';')
            .filter_map(|pair| cookie_store::RawCookie::parse(pair.trim()).ok())
            .map(|c| (c.name().to_owned(), c.value().to_owned()))
            .collect();
        Self(RwLock::new(BeikeCookies {
            unscoped_pasted,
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
            state.apply_server_cookie(cookie, url);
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
                    .unscoped_pasted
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
struct BeikeSessionState {
    configured_cookie: String,
    session: BeikeSession,
}

pub(crate) struct BeikeSessionManager {
    http: Arc<PoliteHttpClient>,
    state: RwLock<BeikeSessionState>,
}

impl BeikeSessionManager {
    pub(crate) fn new(http: Arc<PoliteHttpClient>) -> Self {
        Self {
            http,
            state: RwLock::new(BeikeSessionState::default()),
        }
    }

    pub(crate) fn set_cookie(&self, cookie: &str) {
        let cleaned = cookie.replace(['\r', '\n'], " ").trim().to_string();
        self.replace_session_with_cookie(cleaned);
    }

    fn replace_session_with_cookie(&self, cleaned: String) {
        let mut guard = self.state.write().unwrap_or_else(|e| e.into_inner());
        guard.session = BeikeSession::new(&cleaned);
        guard.configured_cookie = cleaned;
    }

    pub(crate) fn has_cookie(&self) -> bool {
        let guard = self.state.read().unwrap_or_else(|e| e.into_inner());
        !guard.configured_cookie.trim().is_empty()
    }

    pub(crate) fn cookie_meta(&self) -> (bool, String, usize) {
        let guard = self.state.read().unwrap_or_else(|e| e.into_inner());
        format_cookie_meta(Some(guard.configured_cookie.as_str()))
    }

    pub(crate) fn session_mode(&self) -> &'static str {
        if self.has_cookie() {
            "configured"
        } else {
            "guest"
        }
    }

    pub(crate) fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
        self.get_with_policy(url, false)
    }

    pub(crate) fn get_once(&self, url: &str) -> Result<HttpResponse, HttpError> {
        if safe_beike_listing_url(url).as_deref() != Some(url) {
            return Err(HttpError::Other("待复核的贝壳地址无效".into()));
        }
        self.get_with_policy(url, true)
    }

    fn get_with_policy(&self, url: &str, single_get: bool) -> Result<HttpResponse, HttpError> {
        let headers = PoliteHttpClient::build_headers(false);
        let host = PoliteHttpClient::url_host(url);
        let mut last_err = String::new();
        let max_attempts = if single_get { 1 } else { MAX_RETRIES };
        for attempt in 1..=max_attempts {
            let req_res = self.http.run_paced_host(&host, || {
                let client = self
                    .state
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .session
                    .client(single_get);
                client.get(url).headers(headers.clone()).send()
            });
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
                    check_beike_response_gate(url, &final_url, status)?;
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
                                let text = PoliteHttpClient::decode_body(ct.as_deref(), &bytes);
                                if single_get && inline_beike_captcha(&final_url, &text) {
                                    return Err(beike_captcha_error(url));
                                }
                                if PoliteHttpClient::has_block_body_marker(&text) {
                                    if !single_get && inline_beike_captcha(&final_url, &text) {
                                        return Err(beike_captcha_error(url));
                                    }
                                    return Err(HttpError::Blocked(
                                        format!(
                                            "Source returned anti-bot/CAPTCHA interstitial (status={status}, url={url})"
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_settings_accept_separate_lines_and_two_columns() {
        let expected = "fixture=a=b; city=fz";
        for input in [
            "fixture=a=b;city=fz",
            "Cookie: fixture=a=b\r\nCookie: city=fz",
            "fixture\ta=b\n\ncity\tfz",
        ] {
            assert_eq!(validate_beike_cookie_header(input), Ok(expected.into()));
        }
        assert_eq!(validate_beike_cookie_header("  "), Ok(String::new()));
        for invalid in ["=a", "Cookie:", "Set-Cookie: fixture=a; Path=/", "fixture=a\nHost: example.test", "fixture\ta\tmore", "alert(1)"] {
            assert!(validate_beike_cookie_header(invalid).is_err());
        }
    }

    #[test]
    fn response_cookie_values_without_labels_are_not_login_settings() {
        let error = validate_beike_cookie_header("Set-Cookie: demo=one").unwrap_err();
        for raw in [
            "demo=one; Expires=Wed, 09-Dec-26 03:00:00 GMT; Max-Age=1800; Domain=.example.test; Path=/\\\r\nsecond=two; Domain=.example.test; Path=/",
            "demo=one; eXpIrEs=Wed, 09 Dec 2026 03:00:00 GMT",
            "demo=one; MAX-AGE=1800",
            "demo=one\nDomain\t.example.test",
            "demo=one; Path=/",
            "demo=one; HttpOnly",
            "demo=one; SameSite=Lax",
        ] {
            assert_eq!(validate_beike_cookie_header(raw), Err(error));
        }
        assert!(validate_beike_cookie_header("demo=Domain%3Dexample.test; next=Max-Age=1800").is_ok());
    }

    #[test]
    fn one_shot_transport_issues_one_get_on_redirect_or_server_error() {
        for status in [302, 503] {
            let server = tiny_http::Server::http(("127.0.0.1", 0)).unwrap();
            let addr = server.server_addr().to_ip().unwrap();
            let http = Arc::new(PoliteHttpClient::new());
            let session_mgr = BeikeSessionManager::new(http);
            let local_url = format!("http://{addr}/ershoufang/");
            {
                let guard = session_mgr.state.read().unwrap();
                let client = guard
                    .session
                    .builder(true)
                    .no_proxy()
                    .timeout(Duration::from_secs(2))
                    .build()
                    .unwrap();
                guard.session.single_get_client.set(client).unwrap();
            }
            let result = thread::scope(|scope| {
                let call = scope.spawn(|| session_mgr.get_with_policy(&local_url, true));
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
        assert_eq!(captcha.verification_url(), Some(original));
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
        let captcha =
            "https://hip.ke.com/captcha?location=https%3A%2F%2Ffz.ke.com%2Fershoufang%2Fc123%2F&ext=private";
        let error =
            check_beike_response_gate(&format!("{page}?hidden=yes"), captcha, 200).unwrap_err();
        assert_eq!(error.verification_url(), Some(page));
        assert_eq!(error.to_string(), "SourceBlocked: 贝壳要求人工安全验证");
        assert!(!format!("{error:?}").contains("private"));
        let api =
            check_beike_response_gate("https://fz.ke.com/api/headerSearch", captcha, 200)
                .unwrap_err();
        assert!(api.verification_url().is_none());
        for (status, target) in [
            (429, page),
            (403, page),
            (521, page),
            (200, "https://hip.ke.com.invalid/captcha"),
            (200, "https://hip.ke.com/other"),
            (200, "https://example.com/?hint=hip.ke.com/captcha"),
        ] {
            assert!(check_beike_response_gate(page, target, status)
                .unwrap_err()
                .verification_url()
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
        assert!(!is_legacy_beike_captcha(&legacy(
            "https://hip.ke.com.invalid/captcha?ext=test"
        )));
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
        assert!(!inline_beike_captcha(
            page,
            "<title>安全验证</title><script>let label='请完成安全验证'</script>"
        ));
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
        let http = Arc::new(PoliteHttpClient::new());
        let session_mgr = BeikeSessionManager::new(Arc::clone(&http));
        let current = || session_mgr.state.read().unwrap().session.cookies.clone();
        let url = "https://fz.ke.com/";
        let guest = current();
        receive(&guest, url, &["guest=yes; Path=/"]);
        assert_eq!(outgoing(&current(), url), ["guest=yes"]);
        assert_eq!(session_mgr.session_mode(), "guest");

        session_mgr.set_cookie("sid=initial");
        let initial = current();
        assert_eq!(outgoing(&initial, url), ["sid=initial"]);
        assert_eq!(session_mgr.session_mode(), "configured");
        assert!(http.cookie_for_host("fz.lianjia.com").is_none());
        assert!(http.cookie_for_host("fz.ke.com").is_none());

        session_mgr.set_cookie("sid=replaced");
        let replaced = current();
        receive(&initial, url, &["sid=late; Path=/"]);
        assert_eq!(outgoing(&replaced, url), ["sid=replaced"]);

        session_mgr.set_cookie("");
        receive(&replaced, url, &["sid=late; Path=/"]);
        assert!(outgoing(&current(), url).is_empty());
        assert_eq!(session_mgr.session_mode(), "guest");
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
