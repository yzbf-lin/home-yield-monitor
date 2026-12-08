use crate::analytics::norm_name;
use regex::Regex;
use scraper::ElementRef;
use serde_json::Value;
use std::sync::LazyLock;

static RE_WS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
static RE_FLOAT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+(?:\.\d+)?)").unwrap());
pub static RE_AREA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d+(?:\.\d+)?)\s*(?:㎡|m²|平方米|平米|平)").unwrap());
pub static RE_ROOMS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+室\d*厅?\d*卫?)").unwrap());
pub static RE_YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d{4})年").unwrap());

macro_rules! sel {
    ($css:literal) => {{
        static SELECTOR: ::std::sync::LazyLock<::scraper::Selector> =
            ::std::sync::LazyLock::new(|| ::scraper::Selector::parse($css).unwrap());
        &*SELECTOR
    }};
}
pub(crate) use sel;

pub fn clean_text(text: &str) -> String {
    RE_WS.replace_all(text, " ").trim().to_string()
}

pub fn elem_text(el: ElementRef<'_>, sep: &str) -> String {
    let joined: String = el.text().collect::<Vec<_>>().join(sep);
    clean_text(&joined)
}

pub fn parse_float(text: &str) -> Option<f64> {
    RE_FLOAT
        .captures(text)
        .and_then(|c| c[1].parse::<f64>().ok())
}

pub fn parse_comma_float(text: &str) -> Option<f64> {
    let cleaned = text.replace(',', "");
    parse_float(&cleaned)
}

pub(crate) fn json_id(obj: &Value, key: &str) -> Option<String> {
    match obj.get(key)? {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

pub fn percent_encode_utf8(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

pub fn abs_url(href: &str, base_origin: &str) -> String {
    let href = href.trim();
    if href.is_empty() {
        return String::new();
    }
    if href.starts_with("http://") || href.starts_with("https://") {
        return href.to_string();
    }
    if href.starts_with("//") {
        return format!("https:{href}");
    }
    let origin = base_origin.trim_end_matches('/');
    if href.starts_with('/') {
        format!("{origin}{href}")
    } else {
        format!("{origin}/{href}")
    }
}

pub fn extract_balanced_json_after<'a>(html: &'a str, marker: &str) -> Option<&'a str> {
    let start_pos = html.find(marker)?;
    let after = &html[start_pos + marker.len()..];
    let brace_rel = after.find('{')?;
    let bytes = &after.as_bytes()[brace_rel..];
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escaped = false;

    for (i, &b) in bytes.iter().enumerate() {
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&after[brace_rel..=brace_rel + i]);
                }
            }
            _ => {}
        }
    }
    None
}

pub fn pick_best_candidate<'a, T>(
    items: &'a [T],
    name_fn: impl Fn(&T) -> &str,
    target_name: &str,
    skip_villa: bool,
) -> Option<&'a T> {
    let kw_norm = norm_name(target_name.trim());
    items
        .iter()
        .find(|it| {
            let n = norm_name(name_fn(it));
            !n.is_empty() && (!skip_villa || !n.contains("别墅")) && n.contains(&kw_norm)
        })
        .or_else(|| items.first())
}
