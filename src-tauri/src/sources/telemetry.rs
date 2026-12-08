use crate::analytics::round_digits;
use crate::beike::session::{
    is_legacy_beike_captcha, legacy_beike_verification_page, safe_beike_listing_url,
};
use crate::config::now_iso;
use crate::http_client::HttpError;
use crate::models::source_display_name;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

const ALL_TRACKED_SOURCES: &[&str] = &[
    "beike",
    "xingfuli",
    "fang",
    "917fc",
    "5i5j",
    "anjuke",
    "wuba",
    "lianjia_beike",
];

const BLOCKED_COOLDOWN_SECS: i64 = 1800;
const ERROR_COOLDOWN_SECS: i64 = 900;
const ERROR_BREAKER_THRESHOLD: u32 = 3;
const MAX_ALERTS: usize = 40;

pub(super) fn lock_or_recover<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn now_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum HealthState {
    #[default]
    Healthy,
    Degraded,
    NeedsCookie,
    CircuitOpen,
    HalfOpen,
}

impl HealthState {
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::Degraded => "degraded",
            Self::NeedsCookie => "needs_cookie",
            Self::CircuitOpen => "circuit_open",
            Self::HalfOpen => "half_open",
        }
    }

    pub(crate) fn from_str_lossy(s: &str) -> Self {
        match s {
            "healthy" => Self::Healthy,
            "degraded" => Self::Degraded,
            "needs_cookie" => Self::NeedsCookie,
            "circuit_open" => Self::CircuitOpen,
            "half_open" => Self::HalfOpen,
            _ => Self::Healthy,
        }
    }
}

fn deserialize_health_state_lossy<'de, D>(deserializer: D) -> Result<HealthState, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<String>::deserialize(deserializer)?;
    Ok(raw
        .as_deref()
        .map(HealthState::from_str_lossy)
        .unwrap_or_default())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct SourceHealthEntry {
    source_id: String,
    #[serde(default, deserialize_with = "deserialize_health_state_lossy")]
    pub(super) state: HealthState,
    #[serde(default)]
    total_requests: u64,
    #[serde(default)]
    ok_count: u64,
    #[serde(default)]
    empty_count: u64,
    #[serde(default)]
    error_count: u64,
    #[serde(default)]
    blocked_count: u64,
    #[serde(default)]
    consecutive_errors: u32,
    #[serde(default)]
    consecutive_empty: u32,
    #[serde(default)]
    avg_latency_ms: u64,
    #[serde(default)]
    last_ok_at: String,
    #[serde(default)]
    last_error_at: String,
    #[serde(default)]
    last_error: String,
    #[serde(default)]
    pub(super) verification_page: Option<String>,
    #[serde(default)]
    breaker_reason: String,
    #[serde(default)]
    cooldown_until_epoch: Option<i64>,
}

pub(super) struct SourceHealthSnapshot {
    pub(super) state: HealthState,
    pub(super) breaker_reason: String,
    pub(super) cooldown_remaining_secs: i64,
    pub(super) json: Value,
}

impl SourceHealthEntry {
    pub(super) fn reset_breaker(&mut self) {
        self.state = HealthState::Healthy;
        self.verification_page = None;
        self.consecutive_errors = 0;
        self.consecutive_empty = 0;
        self.cooldown_until_epoch = None;
        self.breaker_reason.clear();
    }

    pub(super) fn new(source_id: &str) -> Self {
        Self {
            source_id: source_id.to_string(),
            state: HealthState::Healthy,
            total_requests: 0,
            ok_count: 0,
            empty_count: 0,
            error_count: 0,
            blocked_count: 0,
            consecutive_errors: 0,
            consecutive_empty: 0,
            avg_latency_ms: 0,
            last_ok_at: String::new(),
            last_error_at: String::new(),
            last_error: String::new(),
            verification_page: None,
            breaker_reason: String::new(),
            cooldown_until_epoch: None,
        }
    }

    fn effective_state(&self, now_epoch: i64) -> HealthState {
        if self.state == HealthState::CircuitOpen {
            if let Some(until) = self.cooldown_until_epoch {
                if now_epoch >= until {
                    return HealthState::HalfOpen;
                }
            }
        }
        self.state
    }

    fn cooldown_remaining_secs(&self, now_epoch: i64) -> i64 {
        if self.state != HealthState::CircuitOpen {
            return 0;
        }
        self.cooldown_until_epoch
            .map(|u| (u - now_epoch).max(0))
            .unwrap_or(0)
    }

    fn success_rate_pct(&self) -> Option<f64> {
        if self.total_requests == 0 {
            return None;
        }
        let non_err = self.ok_count + self.empty_count;
        Some(round_digits(
            (non_err as f64 / self.total_requests as f64) * 100.0,
            1,
        ))
    }

    fn to_json(&self, now_epoch: i64) -> Value {
        let eff_state = self.effective_state(now_epoch);
        let rem = self.cooldown_remaining_secs(now_epoch);
        let mut entry = json!({
            "source_id": self.source_id,
            "name": source_display_name(&self.source_id),
            "state": eff_state.as_str(),
            "total_requests": self.total_requests,
            "ok_count": self.ok_count,
            "empty_count": self.empty_count,
            "error_count": self.error_count,
            "blocked_count": self.blocked_count,
            "consecutive_errors": self.consecutive_errors,
            "consecutive_empty": self.consecutive_empty,
            "success_rate_pct": self.success_rate_pct(),
            "avg_latency_ms": self.avg_latency_ms,
            "last_ok_at": self.last_ok_at,
            "last_error_at": self.last_error_at,
            "last_error": self.last_error,
            "breaker_reason": self.breaker_reason,
            "cooldown_until_epoch": self.cooldown_until_epoch,
            "cooldown_remaining_secs": rem,
        });
        if self.source_id == "beike"
            && matches!(eff_state, HealthState::CircuitOpen | HealthState::HalfOpen)
        {
            if let Some(page) = &self.verification_page {
                entry["verification_page"] = json!(page);
            }
        }
        entry
    }

    fn to_snapshot(&self, now_epoch: i64) -> SourceHealthSnapshot {
        SourceHealthSnapshot {
            state: self.effective_state(now_epoch),
            breaker_reason: self.breaker_reason.clone(),
            cooldown_remaining_secs: self.cooldown_remaining_secs(now_epoch),
            json: self.to_json(now_epoch),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceAlert {
    pub timestamp: String,
    pub source_id: String,
    pub source_name: String,
    pub level: String,
    pub kind: String,
    pub message: String,
}

impl SourceAlert {
    fn blocked(source_id: &str, timestamp: &str) -> Self {
        Self {
            timestamp: timestamp.to_string(),
            source_id: source_id.to_string(),
            source_name: source_display_name(source_id).to_string(),
            level: "error".to_string(),
            kind: "blocked".to_string(),
            message: format!(
                "{} 触发风控/验证码已自动熔断（冷却 30 分钟），其余数据源不受影响",
                source_display_name(source_id)
            ),
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct TelemetryState {
    pub(super) entries: BTreeMap<String, SourceHealthEntry>,
    alerts: VecDeque<SourceAlert>,
    pub(super) updated_at: String,
}

pub struct SourceHealthRegistry {
    inner: Mutex<TelemetryState>,
}

impl Default for SourceHealthRegistry {
    fn default() -> Self {
        Self::new()
    }
}

fn is_repeat_local_gate_incident(source_id: &str, state: HealthState, err: &HttpError) -> bool {
    source_id == "beike"
        && matches!(state, HealthState::CircuitOpen | HealthState::HalfOpen)
        && matches!(err, HttpError::Blocked(reason) if reason.is_local_gate())
}

impl SourceHealthRegistry {
    pub(crate) fn new() -> Self {
        let mut entries = BTreeMap::new();
        for &id in ALL_TRACKED_SOURCES {
            entries.insert(id.to_string(), SourceHealthEntry::new(id));
        }
        Self {
            inner: Mutex::new(TelemetryState {
                entries,
                alerts: VecDeque::new(),
                updated_at: String::new(),
            }),
        }
    }

    pub(super) fn lock_state(&self) -> MutexGuard<'_, TelemetryState> {
        lock_or_recover(&self.inner)
    }

    fn push_alert_locked(st: &mut TelemetryState, alert: SourceAlert) {
        if let Some(last) = st.alerts.front() {
            if last.source_id == alert.source_id
                && last.kind == alert.kind
                && last.message == alert.message
            {
                return;
            }
        }
        st.alerts.push_front(alert);
        while st.alerts.len() > MAX_ALERTS {
            st.alerts.pop_back();
        }
    }

    pub fn can_attempt(&self, source_id: &str) -> Result<bool, String> {
        let mut st = self.lock_state();
        let entry = st
            .entries
            .entry(source_id.to_string())
            .or_insert_with(|| SourceHealthEntry::new(source_id));
        Self::begin_attempt(entry)
    }

    pub(super) fn begin_attempt(entry: &mut SourceHealthEntry) -> Result<bool, String> {
        let now = now_epoch_secs();
        if entry.state == HealthState::CircuitOpen {
            if let Some(until) = entry.cooldown_until_epoch {
                if now < until {
                    let rem_min = ((until - now) + 59) / 60;
                    let reason = if entry.breaker_reason.is_empty() {
                        "熔断冷却中"
                    } else {
                        entry.breaker_reason.as_str()
                    };
                    return Err(format!("{reason}（剩余约 {rem_min} 分钟）"));
                }
                entry.state = HealthState::HalfOpen;
                return Ok(true);
            }
            return Err(format!(
                "{} 已熔断：{}",
                source_display_name(&entry.source_id),
                entry.breaker_reason
            ));
        }
        Ok(false)
    }

    pub fn record_success(&self, source_id: &str, matched_n: usize, elapsed_ms: u64) {
        Self::record_success_locked(&mut self.lock_state(), source_id, matched_n, elapsed_ms);
    }

    pub(super) fn record_success_locked(
        st: &mut TelemetryState,
        source_id: &str,
        matched_n: usize,
        elapsed_ms: u64,
    ) {
        let ts = now_iso();
        let entry = st
            .entries
            .entry(source_id.to_string())
            .or_insert_with(|| SourceHealthEntry::new(source_id));

        let prev_state = entry.state;
        entry.total_requests += 1;
        entry.avg_latency_ms = if entry.avg_latency_ms == 0 {
            elapsed_ms
        } else {
            (entry.avg_latency_ms * 3 + elapsed_ms) / 4
        };
        entry.consecutive_errors = 0;
        entry.verification_page = None;
        entry.last_ok_at = ts.clone();

        if matched_n > 0 {
            entry.ok_count += 1;
            entry.consecutive_empty = 0;
            entry.state = HealthState::Healthy;
            entry.cooldown_until_epoch = None;
            entry.breaker_reason.clear();
            if prev_state != HealthState::Healthy {
                let alert = SourceAlert {
                    timestamp: ts.clone(),
                    source_id: source_id.to_string(),
                    source_name: source_display_name(source_id).to_string(),
                    level: "info".to_string(),
                    kind: "recovered".to_string(),
                    message: format!("{} 已恢复正常采集", source_display_name(source_id)),
                };
                Self::push_alert_locked(st, alert);
            }
        } else {
            entry.empty_count += 1;
            entry.consecutive_empty += 1;
            if matches!(prev_state, HealthState::HalfOpen | HealthState::NeedsCookie) {
                entry.state = HealthState::Healthy;
                entry.cooldown_until_epoch = None;
                entry.breaker_reason.clear();
            } else if entry.consecutive_empty >= 10 && entry.ok_count == 0 {
                entry.state = HealthState::Degraded;
                entry.breaker_reason =
                    "连续 10 次返回空结果（请确认城市覆盖或页面结构变化）".to_string();
                let alert = SourceAlert {
                    timestamp: ts.clone(),
                    source_id: source_id.to_string(),
                    source_name: source_display_name(source_id).to_string(),
                    level: "warn".to_string(),
                    kind: "degraded".to_string(),
                    message: format!(
                        "{} 连续 {} 次空响应，建议点击探活核查",
                        source_display_name(source_id),
                        entry.consecutive_empty
                    ),
                };
                Self::push_alert_locked(st, alert);
            }
        }
        st.updated_at = ts;
    }

    pub fn record_error(
        &self,
        source_id: &str,
        err: &HttpError,
        elapsed_ms: u64,
    ) -> SourceAlert {
        Self::record_error_locked(&mut self.lock_state(), source_id, err, elapsed_ms)
    }

    pub(super) fn record_error_locked(
        st: &mut TelemetryState,
        source_id: &str,
        err: &HttpError,
        elapsed_ms: u64,
    ) -> SourceAlert {
        let ts = now_iso();
        let now_ep = now_epoch_secs();
        let entry = st
            .entries
            .entry(source_id.to_string())
            .or_insert_with(|| SourceHealthEntry::new(source_id));

        let was_half_open = entry.state == HealthState::HalfOpen;
        if is_repeat_local_gate_incident(source_id, entry.state, err) {
            return SourceAlert::blocked(source_id, &entry.last_error_at);
        }
        entry.total_requests += 1;
        if elapsed_ms > 0 {
            entry.avg_latency_ms = if entry.avg_latency_ms == 0 {
                elapsed_ms
            } else {
                (entry.avg_latency_ms * 3 + elapsed_ms) / 4
            };
        }
        entry.last_error_at = ts.clone();
        entry.last_error = truncate_err(&err.to_string(), 220);
        entry.verification_page = if source_id == "beike" {
            err.verification_url().map(str::to_owned)
        } else {
            None
        };

        let alert = match err {
            HttpError::AuthRequired(_) => {
                entry.state = HealthState::NeedsCookie;
                entry.cooldown_until_epoch = None;
                entry.breaker_reason = "需要配置或更新本机浏览器登录 Cookie".to_string();
                SourceAlert {
                    timestamp: ts.clone(),
                    source_id: source_id.to_string(),
                    source_name: source_display_name(source_id).to_string(),
                    level: "warn".to_string(),
                    kind: "needs_cookie".to_string(),
                    message: format!(
                        "{} 需要有效登录 Cookie 或登录态已过期，请在「数据源与 Cookie」中更新",
                        source_display_name(source_id)
                    ),
                }
            }
            HttpError::Blocked(_) => {
                entry.blocked_count += 1;
                entry.consecutive_errors += 1;
                entry.state = HealthState::CircuitOpen;
                entry.cooldown_until_epoch = Some(now_ep + BLOCKED_COOLDOWN_SECS);
                entry.breaker_reason = "触发风控/验证码，已自动熔断并冷却 30 分钟".to_string();
                SourceAlert::blocked(source_id, &ts)
            }
            HttpError::Other(_) => {
                entry.error_count += 1;
                entry.consecutive_errors += 1;
                if was_half_open || entry.consecutive_errors >= ERROR_BREAKER_THRESHOLD {
                    entry.state = HealthState::CircuitOpen;
                    entry.cooldown_until_epoch = Some(now_ep + ERROR_COOLDOWN_SECS);
                    entry.breaker_reason = format!(
                        "连续 {} 次超时/服务端异常，已熔断冷却 15 分钟",
                        entry.consecutive_errors
                    );
                    SourceAlert {
                        timestamp: ts.clone(),
                        source_id: source_id.to_string(),
                        source_name: source_display_name(source_id).to_string(),
                        level: "error".to_string(),
                        kind: "error_breaker".to_string(),
                        message: format!(
                            "{} 连续 {} 次请求失败已自动熔断（冷却 15 分钟），由备源接管",
                            source_display_name(source_id),
                            entry.consecutive_errors
                        ),
                    }
                } else {
                    entry.state = HealthState::Degraded;
                    entry.breaker_reason =
                        format!("最近请求异常（连续 {} 次）", entry.consecutive_errors);
                    SourceAlert {
                        timestamp: ts.clone(),
                        source_id: source_id.to_string(),
                        source_name: source_display_name(source_id).to_string(),
                        level: "warn".to_string(),
                        kind: "degraded".to_string(),
                        message: format!(
                            "{} 单次请求异常（连续 {}/{} 次）：{}",
                            source_display_name(source_id),
                            entry.consecutive_errors,
                            ERROR_BREAKER_THRESHOLD,
                            truncate_err(&entry.last_error, 90)
                        ),
                    }
                }
            }
        };

        Self::push_alert_locked(st, alert.clone());
        st.updated_at = ts;
        alert
    }

    pub(super) fn record_degraded(&self, source_id: &str, kind: &str, reason: &str) -> SourceAlert {
        let ts = now_iso();
        let mut st = self.lock_state();
        let entry = st
            .entries
            .entry(source_id.to_string())
            .or_insert_with(|| SourceHealthEntry::new(source_id));
        if entry.state == HealthState::Healthy {
            entry.state = HealthState::Degraded;
        }
        entry.verification_page = None;
        entry.breaker_reason = reason.to_string();
        let alert = SourceAlert {
            timestamp: ts.clone(),
            source_id: source_id.to_string(),
            source_name: source_display_name(source_id).to_string(),
            level: "warn".to_string(),
            kind: kind.to_string(),
            message: format!("{}：{}", source_display_name(source_id), reason),
        };
        Self::push_alert_locked(&mut st, alert.clone());
        st.updated_at = ts;
        alert
    }

    pub(crate) fn reset_source_state(&self, source_id: &str) {
        let ts = now_iso();
        let mut st = self.lock_state();
        if let Some(entry) = st.entries.get_mut(source_id) {
            entry.reset_breaker();
        }
        st.updated_at = ts;
    }

    pub(super) fn reset_all(&self, clear_stats: bool) {
        let ts = now_iso();
        let mut st = self.lock_state();
        if clear_stats {
            st.entries.clear();
            for &id in ALL_TRACKED_SOURCES {
                st.entries.insert(id.to_string(), SourceHealthEntry::new(id));
            }
            st.alerts.clear();
        } else {
            for entry in st.entries.values_mut() {
                entry.reset_breaker();
            }
        }
        st.updated_at = ts;
    }

    pub fn set_cooldown_for_test(&self, source_id: &str, cooldown_until_epoch: i64, reason: &str) {
        let mut st = self.lock_state();
        let entry = st
            .entries
            .entry(source_id.to_string())
            .or_insert_with(|| SourceHealthEntry::new(source_id));
        entry.state = HealthState::CircuitOpen;
        entry.cooldown_until_epoch = Some(cooldown_until_epoch);
        entry.breaker_reason = reason.to_string();
    }

    pub fn get_entry_json(&self, source_id: &str) -> Value {
        let now = now_epoch_secs();
        let st = self.lock_state();
        st.entries
            .get(source_id)
            .map(|e| e.to_json(now))
            .unwrap_or_else(|| SourceHealthEntry::new(source_id).to_json(now))
    }

    pub(super) fn get_entry_snapshot(&self, source_id: &str) -> SourceHealthSnapshot {
        let now = now_epoch_secs();
        let st = self.lock_state();
        st.entries
            .get(source_id)
            .map(|e| e.to_snapshot(now))
            .unwrap_or_else(|| SourceHealthEntry::new(source_id).to_snapshot(now))
    }

    pub(crate) fn snapshot_summary_json(&self) -> Value {
        let now = now_epoch_secs();
        let st = self.lock_state();
        let mut by_source = Map::new();
        for &id in ALL_TRACKED_SOURCES {
            let e = st
                .entries
                .get(id)
                .cloned()
                .unwrap_or_else(|| SourceHealthEntry::new(id));
            by_source.insert(id.to_string(), e.to_json(now));
        }
        let alerts: Vec<SourceAlert> = st.alerts.iter().take(15).cloned().collect();
        json!({
            "updated_at": st.updated_at,
            "by_source": by_source,
            "alerts": alerts,
        })
    }

    pub fn recent_alerts(&self, limit: usize) -> Vec<SourceAlert> {
        let st = self.lock_state();
        st.alerts.iter().take(limit).cloned().collect()
    }

    pub(crate) fn export_json(&self) -> Value {
        let st = self.lock_state();
        serde_json::to_value(&*st).unwrap_or_else(|_| json!({}))
    }

    pub(crate) fn load_json(&self, val: &Value) {
        let mut saved = val.clone();
        if let Some(entries) = saved.get_mut("entries").and_then(Value::as_object_mut) {
            for (id, row) in entries {
                let Some(entry) = row.as_object_mut() else {
                    continue;
                };
                if id != "beike" || entry.get("source_id").and_then(Value::as_str) != Some("beike")
                {
                    entry.remove("verification_page");
                    continue;
                }
                let field = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or_default();
                let last_error = field("last_error");
                let state = HealthState::from_str_lossy(field("state"));
                let page = if matches!(state, HealthState::CircuitOpen | HealthState::HalfOpen) {
                    match entry.get("verification_page") {
                        Some(value) => value.as_str().and_then(safe_beike_listing_url),
                        None if field("last_ok_at").is_empty()
                            || field("last_ok_at") < field("last_error_at") =>
                        {
                            legacy_beike_verification_page(last_error)
                        }
                        None => None,
                    }
                } else {
                    None
                };
                if is_legacy_beike_captcha(last_error) {
                    entry.insert(
                        "last_error".into(),
                        json!("SourceBlocked: 贝壳要求人工安全验证"),
                    );
                }
                entry.insert("verification_page".into(), json!(page));
            }
        }
        if let Ok(mut parsed) = serde_json::from_value::<TelemetryState>(saved) {
            for &id in ALL_TRACKED_SOURCES {
                parsed
                    .entries
                    .entry(id.to_string())
                    .or_insert_with(|| SourceHealthEntry::new(id));
            }
            let mut st = self.lock_state();
            *st = parsed;
        }
    }
}

fn truncate_err(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push('…');
    }
    out
}
