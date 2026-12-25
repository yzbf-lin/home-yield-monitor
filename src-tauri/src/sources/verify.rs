use super::telemetry::{HealthState, SourceHealthEntry, SourceHealthRegistry};
use super::{panic_payload_message, SourceManager};
use crate::analytics::{matches_community, median_of, round_digits};
use crate::beike::session::safe_beike_listing_url;
use crate::beike::{rent_verification_url, sale_search_url, verification_list_url};
use crate::cities::{resolve_city, CityInfo};
use crate::http_client::HttpError;
use crate::models::{source_display_name, Community, ListingRecord};
use serde_json::{json, Value};
use std::sync::{MutexGuard, TryLockError};
use std::time::Instant;

#[derive(Default)]
struct ChannelProbeStats {
    raw: usize,
    matched: usize,
    median: Option<f64>,
    error: String,
}

fn eval_probe_channel(
    res: &Result<(Vec<ListingRecord>, Value), HttpError>,
    probe_comm: &Community,
    is_sale: bool,
) -> ChannelProbeStats {
    match res {
        Ok((recs, _)) => {
            let vals: Vec<f64> = recs
                .iter()
                .filter(|x| matches_community(x, probe_comm))
                .filter_map(|x| {
                    if is_sale {
                        x.unit_price_sqm
                    } else {
                        x.rent_per_sqm_month
                    }
                })
                .collect();
            ChannelProbeStats {
                raw: recs.len(),
                matched: vals.len(),
                median: median_of(&vals).map(|v| round_digits(v, if is_sale { 0 } else { 2 })),
                error: String::new(),
            }
        }
        Err(e) => ChannelProbeStats {
            error: e.to_string(),
            ..Default::default()
        },
    }
}

fn classify_probe_status(sale_m: usize, rent_m: usize, bm: Option<f64>, note: &str) -> &'static str {
    if note.contains("AuthRequired") {
        HealthState::NeedsCookie.as_str()
    } else if sale_m > 0 || rent_m > 0 || bm.is_some() {
        "ok"
    } else if note.contains("SourceBlocked") {
        "blocked"
    } else if !note.is_empty() {
        "error"
    } else {
        "empty"
    }
}

fn build_probe_row(
    id: &str,
    name: &str,
    status: &str,
    latency_ms: u64,
    (sale, rent): (ChannelProbeStats, ChannelProbeStats),
    bm: Option<f64>,
    note: String,
) -> Value {
    json!({
        "id": id, "name": name, "supported_city": true, "status": status, "latency_ms": latency_ms,
        "sale_raw": sale.raw, "sale_matched": sale.matched, "sale_unit_median": sale.median,
        "rent_raw": rent.raw, "rent_matched": rent.matched, "rent_unit_median": rent.median,
        "benchmark_price_sqm": bm, "note": note,
    })
}

fn unsupported_probe_row(id: &str, name: &str, note: String) -> Value {
    json!({
        "id": id, "name": name, "supported_city": false,
        "status": "unsupported_city", "latency_ms": 0, "note": note,
    })
}

fn join_probe_row(id: &str, handle: std::thread::ScopedJoinHandle<'_, Value>) -> Value {
    handle.join().unwrap_or_else(|payload| {
        eprintln!(
            "[sources] probe worker '{id}' panicked: {}",
            panic_payload_message(payload.as_ref())
        );
        json!({"id": id, "status": "error"})
    })
}

enum BeikeCheckTarget {
    LastBlocked,
    Rent(String),
    SaleCookieTest,
}

fn beike_check_result(status: &str, message: &str, page: Option<&str>) -> Value {
    let mut result = json!({
        "source_id": "beike", "ok": matches!(status, "ok" | "empty"),
        "status": status, "message": message, "fetched_count": 0, "latency_ms": 0, "attempted": false,
    });
    if let Some(url) = page {
        result["page_url"] = json!(url);
    }
    result
}

fn concurrent_gate_changed(entry: &SourceHealthEntry, expected_page: Option<&str>) -> bool {
    let other_page = entry
        .verification_page
        .as_deref()
        .is_some_and(|url| Some(url) != expected_page);
    entry.state == HealthState::NeedsCookie || other_page
}

impl SourceManager {
    pub(crate) fn verify_beike_access(&self, target: &str, city: &str, keyword: &str) -> Value {
        self.verify_beike_access_with(target, city, keyword, |page| {
            self.beike.verify_public_page(page)
        })
    }

    fn verify_beike_access_with(
        &self,
        target: &str,
        city: &str,
        keyword: &str,
        check: impl FnOnce(&str) -> Result<usize, HttpError>,
    ) -> Value {
        let target = match target {
            "last_blocked" => BeikeCheckTarget::LastBlocked,
            "rent" => {
                let Some(code) = resolve_city(city).and_then(|c| c.lianjia_code) else {
                    return beike_check_result(
                        "unsupported_city",
                        "该城市没有可用的贝壳租房入口",
                        None,
                    );
                };
                let Some(page) = rent_verification_url(&code, keyword) else {
                    return beike_check_result(
                        "invalid_target",
                        "无法为该关键词生成贝壳租房列表页",
                        None,
                    );
                };
                BeikeCheckTarget::Rent(page)
            }
            _ => {
                return beike_check_result(
                    "invalid_target",
                    "请选择上次受限页面或指定城市租房页",
                    None,
                )
            }
        };
        let (_guard, page) = match self.begin_beike_check(target) {
            Ok(permit) => permit,
            Err(response) => return response,
        };
        let Some(page) = page else {
            return beike_check_result("no_target", "没有可核验的房源页面", None);
        };
        let start = Instant::now();
        let outcome = check(&page);
        let ms = start.elapsed().as_millis() as u64;
        let attempted = !outcome.as_ref().is_err_and(HttpError::is_local_gate);
        if attempted {
            self.record_beike_check(Some(&page), outcome.as_ref().copied(), ms);
        }
        let mut result = match outcome {
            Ok(0) => beike_check_result(
                "empty",
                "已读取贝壳页面，页面显示没有匹配结果",
                Some(&page),
            ),
            Ok(count) => {
                let message = format!("已读取贝壳页面，解析到 {count} 条记录");
                let mut result = beike_check_result("ok", &message, Some(&page));
                result["fetched_count"] = json!(count);
                result
            }
            Err(error) => {
                let status = match &error {
                    HttpError::Blocked(_) if error.verification_url().is_some() => {
                        "needs_verification"
                    }
                    HttpError::Blocked(_) => "blocked",
                    HttpError::AuthRequired(_) => HealthState::NeedsCookie.as_str(),
                    HttpError::Other(_) => "error",
                };
                let message = if status == HealthState::NeedsCookie.as_str() {
                    self.beike_login_message(attempted)
                } else {
                    error.to_string()
                };
                beike_check_result(status, &message, Some(&page))
            }
        };
        result["attempted"] = json!(attempted);
        result["latency_ms"] = json!(ms);
        result
    }

    fn begin_beike_check(
        &self,
        target: BeikeCheckTarget,
    ) -> Result<(MutexGuard<'_, ()>, Option<String>), Value> {
        let guard = match self.beike_manual_check.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(err)) => err.into_inner(),
            Err(TryLockError::WouldBlock) => {
                return Err(beike_check_result("busy", "贝壳页面核验正在进行", None))
            }
        };
        let mut state = self.telemetry.lock_state();
        let entry = state
            .entries
            .entry("beike".into())
            .or_insert_with(|| SourceHealthEntry::new("beike"));
        let saved = if matches!(entry.state, HealthState::CircuitOpen | HealthState::HalfOpen) {
            entry
                .verification_page
                .as_deref()
                .and_then(safe_beike_listing_url)
        } else {
            None
        };
        let page = match target {
            BeikeCheckTarget::LastBlocked => {
                let Some(page) = saved.as_deref() else {
                    return Err(beike_check_result(
                        "no_target",
                        "没有记录可核验的贝壳受限房源页",
                        None,
                    ));
                };
                if verification_list_url(page).is_none() {
                    return Err(beike_check_result(
                        "invalid_target",
                        "上次受限的页面不是房源列表，请在贝壳官网查看",
                        Some(page),
                    ));
                }
                Some(page.to_owned())
            }
            BeikeCheckTarget::Rent(page) => Some(page),
            BeikeCheckTarget::SaleCookieTest => None,
        };
        if saved.is_some() && saved != page {
            return Err(beike_check_result(
                "invalid_target",
                "请先核验上次受限的房源页",
                saved.as_deref(),
            ));
        }
        if entry.state == HealthState::NeedsCookie || self.beike.needs_login() {
            return Err(beike_check_result(
                HealthState::NeedsCookie.as_str(),
                &self.beike_login_message(false),
                page.as_deref(),
            ));
        }
        match SourceHealthRegistry::begin_attempt(entry) {
            Err(reason) => return Err(beike_check_result("cooldown", &reason, page.as_deref())),
            Ok(true) => self.beike.reset_breakers(),
            Ok(false) if self.beike.is_blocked() => {
                return Err(beike_check_result(
                    "blocked",
                    "贝壳访问当前受限",
                    page.as_deref(),
                ));
            }
            Ok(false) => {}
        }
        Ok((guard, page))
    }

    fn beike_login_message(&self, attempted: bool) -> String {
        let request = if attempted {
            "贝壳对应用本次请求返回了登录要求"
        } else {
            "应用上次访问贝壳时遇到登录要求，本次未发送请求"
        };
        let session = match (self.beike.has_cookie(), attempted) {
            (true, true) => "应用已配置的会话未获接受，请在「数据源与 Cookie」中更新会话后再核验",
            (true, false) => "应用当前已配置会话，请在「数据源与 Cookie」中确认并更新登录会话后再核验",
            (false, _) => "应用当前使用访客会话。浏览器登录后，可在「数据源与 Cookie」中配置应用的贝壳会话",
        };
        format!("{request}。{session}")
    }

    fn record_beike_check(&self, page: Option<&str>, outcome: Result<usize, &HttpError>, ms: u64) {
        let mut st = self.telemetry.lock_state();
        if st
            .entries
            .get("beike")
            .is_some_and(|entry| concurrent_gate_changed(entry, page))
        {
            return;
        }
        match outcome {
            Ok(count) => SourceHealthRegistry::record_success_locked(&mut st, "beike", count, ms),
            Err(err) => {
                SourceHealthRegistry::record_error_locked(&mut st, "beike", err, ms);
            }
        }
    }

    pub(crate) fn test_cookie(
        &self,
        source_id: &str,
        city_query: &str,
        keyword: &str,
    ) -> Result<Value, String> {
        let city = match resolve_city(city_query) {
            Some(city) => city,
            None if source_id == "beike" => {
                return Ok(beike_check_result(
                    "unsupported_city",
                    "无法识别贝壳查询城市",
                    None,
                ))
            }
            None => return Err(format!("无法识别城市 '{city_query}'")),
        };
        let kw = keyword.trim();
        let kw = if source_id != "beike" && kw.is_empty() {
            "中海寰宇"
        } else {
            kw
        };

        if source_id == "beike" && !city.supports_source("beike") {
            return Ok(beike_check_result(
                "unsupported_city",
                &format!("贝壳找房暂未覆盖「{}」", city.name),
                None,
            ));
        }

        let mut result = self.test_cookie_for_city(source_id, &city, kw)?;
        if source_id == "beike" && result["status"] == HealthState::NeedsCookie.as_str() {
            if let Some(page) = city
                .lianjia_code
                .as_deref()
                .and_then(|code| sale_search_url(code, kw))
            {
                result["page_url"] = json!(page);
            }
        }
        Ok(result)
    }

    fn test_cookie_for_city(
        &self,
        source_id: &str,
        city: &CityInfo,
        kw: &str,
    ) -> Result<Value, String> {
        let _beike_guard = if source_id == "beike" {
            match self.begin_beike_check(BeikeCheckTarget::SaleCookieTest) {
                Ok((guard, _)) => Some(guard),
                Err(mut response) => {
                    if matches!(
                        response["status"].as_str(),
                        Some("cooldown" | "invalid_target" | "busy")
                    ) {
                        response["status"] = json!("blocked");
                    }
                    return Ok(response);
                }
            }
        } else {
            self.reset_collector_breaker(source_id);
            self.telemetry.reset_source_state(source_id);
            None
        };

        let t0 = Instant::now();
        let res = match source_id {
            "beike" => self.beike.fetch_sale_listings(city, kw),
            "xingfuli" => self.xingfuli.fetch_sale_listings(&city.fang_code, kw),
            "anjuke" => self
                .anjuke
                .fetch_sale_listings(city.effective_anjuke_code(), kw),
            "wuba" => self.wuba.fetch_sale_listings(&city.fang_code, kw),
            "fang" => self
                .fang
                .fetch_sale_listings(&city.fang_code, kw, None, None),
            other => return Err(format!("不支持对该源执行 Cookie 验证: {other}")),
        };
        let ms = t0.elapsed().as_millis() as u64;

        match res {
            Ok((recs, _)) => {
                if source_id == "beike" {
                    self.record_beike_check(None, Ok(recs.len()), ms);
                } else {
                    self.telemetry.record_success(source_id, recs.len(), ms);
                }
                let mut result = json!({
                    "ok": true,
                    "source_id": source_id,
                    "status": if recs.is_empty() { "empty" } else { "ok" },
                    "latency_ms": ms,
                    "fetched_count": recs.len(),
                });
                if source_id == "beike" {
                    result["attempted"] = json!(true);
                    let area = if kw.is_empty() { "全市" } else { kw };
                    let mut message =
                        format!("已读取「{} · {}」二手房挂牌 {} 条", city.name, area, recs.len());
                    if let Some(first) = recs.first() {
                        message.push_str(&format!("。首条为「{}」", first.title));
                        if let Some(price) = first.total_price_wan {
                            message.push_str(&format!("，挂牌价 {price} 万元"));
                        }
                    }
                    result["message"] = json!(message);
                    result["listings"] = json!(recs);
                } else {
                    result["message"] = json!(format!(
                        "{} 验证通过：在「{} · {}」获取到 {} 条挂牌（耗时 {:.2}s）",
                        source_display_name(source_id),
                        city.name,
                        kw,
                        recs.len(),
                        ms as f64 / 1000.0
                    ));
                }
                Ok(result)
            }
            Err(e) => {
                let attempted = source_id != "beike" || !e.is_local_gate();
                if source_id == "beike" {
                    if attempted {
                        self.record_beike_check(None, Err(&e), ms);
                    }
                } else {
                    self.telemetry.record_error(source_id, &e, ms);
                }
                let st = match &e {
                    HttpError::AuthRequired(_) => HealthState::NeedsCookie.as_str(),
                    HttpError::Blocked(_) => "blocked",
                    HttpError::Other(_) => "error",
                };
                let mut result = json!({
                    "ok": false,
                    "source_id": source_id,
                    "status": st,
                    "latency_ms": ms,
                    "fetched_count": 0,
                    "message": if source_id == "beike" && st == HealthState::NeedsCookie.as_str() {
                        self.beike_login_message(attempted)
                    } else {
                        format!("{} 验证未通过：{}", source_display_name(source_id), e)
                    },
                });
                if source_id == "beike" {
                    result["attempted"] = json!(attempted);
                }
                Ok(result)
            }
        }
    }

    fn eval_probe_pair<F>(
        &self,
        id: &str,
        name: &str,
        probe_comm: &Community,
        five8_blocked_msgs: Option<(&str, &str, bool)>,
        fetch: F,
    ) -> Value
    where
        F: FnOnce() -> (
            Result<(Vec<ListingRecord>, Value), HttpError>,
            Result<(Vec<ListingRecord>, Value), HttpError>,
            Option<f64>,
        ),
    {
        let t0 = Instant::now();
        let (sr, rr, bm) = fetch();
        let ms = t0.elapsed().as_millis() as u64;
        let sale = eval_probe_channel(&sr, probe_comm, true);
        let rent = eval_probe_channel(&rr, probe_comm, false);

        if let Some((sale_msg, rent_msg, rent_first)) = five8_blocked_msgs {
            if sr.is_ok() || rr.is_ok() {
                self.telemetry
                    .record_success(id, sale.matched + rent.matched, ms);
                let checks = if rent_first {
                    [(&rr, rent_msg), (&sr, sale_msg)]
                } else {
                    [(&sr, sale_msg), (&rr, rent_msg)]
                };
                for (res, msg) in checks {
                    if let Err(HttpError::Blocked(_)) = res {
                        self.telemetry
                            .record_degraded(id, HealthState::Degraded.as_str(), msg);
                        break;
                    }
                }
            } else if let Err(e) = &sr {
                self.telemetry.record_error(id, e, ms);
            }
        } else {
            if let Err(e) = &sr {
                self.telemetry.record_error(id, e, ms);
            }
            if let Err(e) = &rr {
                self.telemetry.record_error(id, e, ms);
            }
            if sr.is_ok() || rr.is_ok() {
                self.telemetry
                    .record_success(id, sale.matched + rent.matched, ms);
            }
        }

        let note = [&sale.error, &rent.error]
            .into_iter()
            .filter(|s| !s.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join("；");
        let status = classify_probe_status(sale.matched, rent.matched, bm, &note);
        build_probe_row(id, name, status, ms, (sale, rent), bm, note)
    }

    pub(crate) fn probe_all(&self, city_query: &str, keyword: &str) -> Result<Value, String> {
        let city = resolve_city(city_query)
            .ok_or_else(|| format!("无法识别城市 '{city_query}'"))?;
        let kw = keyword.trim();
        if kw.is_empty() {
            return Err("请输入测试小区关键词".to_string());
        }

        let probe_comm = Community {
            id: None,
            display_name: kw.to_string(),
            province: city.province.clone(),
            city: city.name.clone(),
            city_code: city.fang_code.clone(),
            district: String::new(),
            search_keyword: kw.to_string(),
            fang_newcode: String::new(),
            source_preference: String::new(),
            match_keywords: vec![kw.to_string()],
            exclude_keywords: vec![],
            property_segment: "all".to_string(),
            min_area: None,
            max_area: None,
            room_counts: vec![],
            title_include_keywords: vec![],
            title_exclude_keywords: vec![],
            dedup_similar: true,
            sale_discount_pct: 5.0,
            vacancy_months: 0.5,
            annual_holding_cost_sqm: 12.0,
            tx_cost_pct: 3.0,
            enabled: true,
            notes: String::new(),
            latitude: None,
            longitude: None,
            geo_source: String::new(),
            geo_address: String::new(),
            geo_bizcircle: String::new(),
            geo_updated_at: String::new(),
            created_at: String::new(),
            updated_at: String::new(),
        };

        let results: Vec<Value> = std::thread::scope(|scope| {
            let h_fang = scope.spawn(|| {
                self.eval_probe_pair("fang", "房天下", &probe_comm, None, || {
                    let sr = self.fang.fetch_sale_listings(&city.fang_code, kw, None, None);
                    let rr = self.fang.fetch_rent_listings(&city.fang_code, kw);
                    let bm = self
                        .fang
                        .search_communities(&city.fang_code, kw)
                        .ok()
                        .and_then(|v| {
                            v.first()
                                .and_then(|x| x.get("benchmark_price_sqm"))
                                .and_then(|x| x.as_f64())
                        });
                    (sr, rr, bm)
                })
            });

            let h_xfl = scope.spawn(|| {
                self.eval_probe_pair("xingfuli", "幸福里", &probe_comm, None, || {
                    let sr = self.xingfuli.fetch_sale_listings(&city.fang_code, kw);
                    let rr = self.xingfuli.fetch_rent_listings(&city.fang_code, kw);
                    let bm = self
                        .xingfuli
                        .fetch_benchmark(&city.fang_code, kw)
                        .ok()
                        .flatten()
                        .and_then(|b| b.benchmark_price_sqm);
                    (sr, rr, bm)
                })
            });

            let h_917 = scope.spawn(|| {
                let Some(code) = city.fc917_code.as_deref() else {
                    return unsupported_probe_row(
                        "917fc",
                        "917房产网",
                        format!("当前城市「{}」暂无 917房产网 独立分站", city.name),
                    );
                };
                self.eval_probe_pair("917fc", "917房产网", &probe_comm, None, || {
                    let sr = self.fc917.fetch_sale_listings(code, kw);
                    let rr = self.fc917.fetch_rent_listings(code, kw);
                    let bm = self
                        .fc917
                        .fetch_benchmark(code, kw)
                        .ok()
                        .flatten()
                        .and_then(|b| b.benchmark_price_sqm);
                    (sr, rr, bm)
                })
            });

            let h_5i5j = scope.spawn(|| {
                let Some(code) = city.code_5i5j.as_deref() else {
                    return unsupported_probe_row(
                        "5i5j",
                        "我爱我家",
                        format!("仅覆盖京沪杭宁苏津太锡昌常 10 城，不含「{}」", city.name),
                    );
                };
                self.eval_probe_pair("5i5j", "我爱我家", &probe_comm, None, || {
                    let sr = self.wiwj.fetch_sale_listings(code, kw);
                    let rr = self.wiwj.fetch_rent_listings(code, kw);
                    let bm = self
                        .wiwj
                        .fetch_benchmark(code, kw)
                        .ok()
                        .flatten()
                        .and_then(|b| b.benchmark_price_sqm);
                    (sr, rr, bm)
                })
            });

            let h_beike = scope.spawn(|| {
                if city.lianjia_code.is_none() {
                    return unsupported_probe_row(
                        "beike",
                        "贝壳找房",
                        format!("城市「{}」暂未配置贝壳编码", city.name),
                    );
                }
                match self.telemetry.can_attempt("beike") {
                    Err(reason) => {
                        return json!({
                            "id": "beike", "name": "贝壳找房", "supported_city": true,
                            "status": "blocked", "latency_ms": 0, "note": reason,
                        })
                    }
                    Ok(true) => self.beike.reset_breakers(),
                    Ok(false) => {}
                }
                let t0 = Instant::now();
                let can_continue = || !self.beike.is_blocked() && !self.beike.needs_login();
                let sr = self.beike.fetch_sale_listings(&city, kw);
                let rr = can_continue().then(|| self.beike.fetch_rent_listings(&city, kw));
                let br = can_continue().then(|| self.beike.fetch_benchmark(&city, kw));
                let ms = t0.elapsed().as_millis() as u64;
                if let Err(e) = &sr {
                    self.telemetry.record_error("beike", e, ms);
                }
                if let Some(Err(e)) = &rr {
                    self.telemetry.record_error("beike", e, ms);
                }
                let sale = eval_probe_channel(&sr, &probe_comm, true);
                let rent = rr
                    .as_ref()
                    .map(|r| eval_probe_channel(r, &probe_comm, false))
                    .unwrap_or_default();
                let (bm, berr) = match br {
                    Some(Ok(info)) => (info.and_then(|b| b.benchmark_price_sqm), String::new()),
                    Some(Err(e)) => {
                        self.telemetry.record_error("beike", &e, ms);
                        (None, e.to_string())
                    }
                    None => (None, String::new()),
                };
                if sale.error.is_empty() && rent.error.is_empty() && berr.is_empty() {
                    self.telemetry
                        .record_success("beike", sale.matched + rent.matched, ms);
                }
                let note = [sale.error.clone(), rent.error.clone(), berr]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("；");
                let st = if self.beike.needs_login() {
                    HealthState::NeedsCookie.as_str()
                } else if self.beike.is_blocked() {
                    "blocked"
                } else {
                    classify_probe_status(sale.matched, rent.matched, bm, &note)
                };
                build_probe_row("beike", "贝壳找房", st, ms, (sale, rent), bm, note)
            });

            let h_58_group =
                scope.spawn(|| self.probe_five8_family_sequentially(&city, kw, &probe_comm));

            let h_lj = scope.spawn(|| {
                let t0 = Instant::now();
                let lj = self.lianjia.fetch_supply_info(Some(&city), kw);
                let ms = t0.elapsed().as_millis() as u64;
                self.telemetry
                    .record_success("lianjia_beike", usize::from(lj.is_some()), ms);
                match lj {
                    Some(info) => json!({
                        "id": "lianjia_beike",
                        "name": format!("{} 公开体量", source_display_name(&info.provider)),
                        "supported_city": true,
                        "status": "ok",
                        "latency_ms": ms,
                        "sale_matched": info.sale_count,
                        "rent_matched": info.rent_count,
                        "note": format!("历史成交 {} 套 · {}", info.deal_count.map(|x| x.to_string()).unwrap_or_else(|| "—".into()), info.title),
                    }),
                    None => json!({
                        "id": "lianjia_beike",
                        "name": "链家 / 贝壳公开体量",
                        "supported_city": city.lianjia_code.is_some(),
                        "status": if city.lianjia_code.is_some() { "empty" } else { "unsupported_city" },
                        "latency_ms": ms,
                        "note": if city.lianjia_code.is_some() { "未匹配到该小区" } else { "城市暂未配置链家/贝壳编码" },
                    }),
                }
            });

            let (row_ajk, row_wuba) = h_58_group.join().unwrap_or_else(|payload| {
                let detail = panic_payload_message(payload.as_ref());
                eprintln!("[sources] probe worker 'anjuke/wuba' panicked: {detail}");
                (
                    json!({"id": "anjuke", "status": "error"}),
                    json!({"id": "wuba", "status": "error"}),
                )
            });
            vec![
                join_probe_row("beike", h_beike),
                join_probe_row("xingfuli", h_xfl),
                join_probe_row("fang", h_fang),
                join_probe_row("917fc", h_917),
                join_probe_row("5i5j", h_5i5j),
                row_ajk,
                row_wuba,
                join_probe_row("lianjia_beike", h_lj),
            ]
        });

        Ok(json!({
            "city": city,
            "keyword": kw,
            "results": results,
            "telemetry": self.telemetry.snapshot_summary_json(),
        }))
    }

    fn probe_five8_family_sequentially(
        &self,
        city: &CityInfo,
        kw: &str,
        probe_comm: &Community,
    ) -> (Value, Value) {
        let acode = city.effective_anjuke_code();
        let row_ajk = self.eval_probe_pair(
            "anjuke",
            "安居客移动",
            probe_comm,
            Some((
                "售房端遇验证码已隔离，租房端可用",
                "租房端遇验证码已隔离，售房端可用",
                false,
            )),
            || {
                (
                    self.anjuke.fetch_sale_listings(acode, kw),
                    self.anjuke.fetch_rent_listings(acode, kw),
                    None,
                )
            },
        );
        let row_wuba = self.eval_probe_pair(
            "wuba",
            "58同城移动",
            probe_comm,
            Some((
                "售房端遇风控已隔离，租房端可用",
                "租房端遇风控已隔离，二手房端可用",
                true,
            )),
            || {
                (
                    self.wuba.fetch_sale_listings(&city.fang_code, kw),
                    self.wuba.fetch_rent_listings(&city.fang_code, kw),
                    None,
                )
            },
        );
        (row_ajk, row_wuba)
    }
}

#[cfg(test)]
mod verification_page_tests {
    use super::*;
    use crate::beike::session::beike_captcha_error;
    use crate::http_client::{BlockedReason, PoliteHttpClient};
    use std::sync::Arc;

    const LISTING: &str = "https://fz.ke.com/ershoufang/c123/";
    const OLD_ERROR: &str = "SourceBlocked: Source gated by anti-bot/CAPTCHA/rate-limit (status=200, url=https://hip.ke.com/captcha?ext=ignored&location=https%3A%2F%2Ffz.ke.com%2Fershoufang%2Fc123%2F)";

    fn no_request(_: &str) -> Result<usize, HttpError> {
        panic!("unexpected HTTP attempt")
    }

    #[test]
    fn manual_check_validates_target_and_preserves_prior_incident() {
        let sources = SourceManager::new(Arc::new(PoliteHttpClient::new()));
        for (target, city, status) in [
            ("last_blocked", "福州", "no_target"),
            ("https://example.org", "福州", "invalid_target"),
            ("rent", "unrecognized", "unsupported_city"),
        ] {
            let result = sources.verify_beike_access_with(target, city, "", no_request);
            assert_eq!(result["status"], status);
            assert_eq!(result["attempted"], false);
        }
        sources
            .telemetry
            .record_error("beike", &beike_captcha_error(LISTING), 1);
        let incident = sources.telemetry.export_json();
        let mismatched = sources.verify_beike_access_with("rent", "厦门", "", no_request);
        assert_eq!(mismatched["status"], "invalid_target");
        assert_eq!(mismatched["page_url"], LISTING);
        let waiting = sources.verify_beike_access_with("last_blocked", "", "", no_request);
        assert_eq!(waiting["status"], "cooldown");
        assert_eq!(waiting["page_url"], LISTING);
        assert_eq!(
            sources.test_cookie("beike", "福州", "").unwrap()["attempted"],
            false
        );
        assert_eq!(sources.telemetry.export_json(), incident);

        sources
            .telemetry
            .set_cooldown_for_test("beike", 1, "已到期");
        let verified = sources.verify_beike_access_with(
            "last_blocked",
            "https://example.org",
            "ignored",
            |url| {
                assert_eq!(url, LISTING);
                let duplicate =
                    sources.verify_beike_access_with("last_blocked", "", "", no_request);
                assert_eq!(duplicate["status"], "busy");
                Ok(3)
            },
        );
        assert_eq!(verified["ok"], true);
        assert_eq!(verified["fetched_count"], 3);
        assert_eq!(verified["attempted"], true);
        assert!(sources.telemetry.get_entry_json("beike")["verification_page"].is_null());

        let detail = "https://fz.ke.com/ershoufang/123.html";
        sources
            .telemetry
            .record_error("beike", &beike_captcha_error(detail), 1);
        sources
            .telemetry
            .set_cooldown_for_test("beike", 1, "已到期");
        let before = sources.telemetry.export_json();
        let unsupported = sources.verify_beike_access_with("last_blocked", "", "", no_request);
        assert_eq!(unsupported["status"], "invalid_target");
        assert_eq!(unsupported["attempted"], false);
        assert_eq!(sources.telemetry.export_json(), before);
    }

    #[test]
    fn manual_rent_check_distinguishes_empty_captcha_and_login() {
        let sources = SourceManager::new(Arc::new(PoliteHttpClient::new()));
        let url = rent_verification_url("fz", "小区").unwrap();
        let empty = sources.verify_beike_access_with("rent", "福州", "小区", |page| {
            assert_eq!(page, url);
            Ok(0)
        });
        assert_eq!(empty["status"], "empty");
        assert_eq!(empty["ok"], true);

        let blocked = sources
            .verify_beike_access_with("rent", "福州", "小区", |page| Err(beike_captcha_error(page)));
        assert_eq!(blocked["status"], "needs_verification");
        assert_eq!(blocked["page_url"], url);
        sources
            .telemetry
            .set_cooldown_for_test("beike", 1, "已到期");
        let login = sources.verify_beike_access_with("rent", "福州", "小区", |_| {
            Err(HttpError::AuthRequired("401".into()))
        });
        assert_eq!(login["status"], "needs_cookie");
        assert_eq!(login["page_url"], url);
        assert_eq!(login["attempted"], true);
        assert!(login["message"].as_str().unwrap().contains("访客会话"));
        let stored = sources.telemetry.export_json();
        let skipped = sources.verify_beike_access_with("rent", "福州", "", no_request);
        assert_eq!(skipped["status"], "needs_cookie");
        assert_eq!(
            skipped["page_url"],
            "https://fz.zu.ke.com/zufang/rt200600000001/"
        );
        assert_eq!(skipped["attempted"], false);
        assert!(skipped["message"].as_str().unwrap().contains("上次"));
        let sale = sources.test_cookie("beike", "北京", " 东 ").unwrap();
        assert_eq!(sale["status"], "needs_cookie");
        assert_eq!(sale["attempted"], false);
        assert_eq!(
            sale["page_url"],
            "https://bj.ke.com/ershoufang/rs%E4%B8%9C/"
        );
        let invalid = sources
            .test_cookie("beike", "北京", "https://example.org/")
            .unwrap();
        assert!(invalid.get("page_url").is_none());
        assert_eq!(sources.telemetry.export_json(), stored);

        sources.telemetry.reset_source_state("beike");
        sources.set_platform_cookie("beike", "fixture=synthetic");
        let rejected = sources.verify_beike_access_with("rent", "福州", "", |_| {
            Err(HttpError::AuthRequired("401".into()))
        });
        assert!(rejected["message"]
            .as_str()
            .unwrap()
            .contains("已配置的会话未获接受"));
    }

    #[test]
    fn successful_check_cannot_clear_a_different_concurrent_gate() {
        let sources = SourceManager::new(Arc::new(PoliteHttpClient::new()));
        sources.verify_beike_access_with("rent", "福州", "", |_| {
            sources
                .telemetry
                .record_error("beike", &beike_captcha_error(LISTING), 1);
            Ok(2)
        });
        let info = sources.telemetry.get_entry_json("beike");
        assert_eq!(info["verification_page"], LISTING);
        assert_eq!(info["state"], "circuit_open");
    }

    #[test]
    fn captcha_link_survives_cooldown_and_reload_until_the_next_result() {
        let telemetry = SourceHealthRegistry::new();
        let captcha = beike_captcha_error(LISTING);
        telemetry.record_error("beike", &captcha, 1);
        let initial = telemetry.get_entry_json("beike");
        assert_eq!(initial["verification_page"], LISTING);
        telemetry.record_error(
            "beike",
            &HttpError::Blocked(BlockedReason::local_gate("circuit open")),
            0,
        );
        assert_eq!(telemetry.get_entry_json("beike"), initial);

        let restored = SourceHealthRegistry::new();
        restored.load_json(&telemetry.export_json());
        restored.set_cooldown_for_test("beike", 1, "过期");
        assert_eq!(restored.can_attempt("beike"), Ok(true));
        assert_eq!(restored.get_entry_json("beike")["verification_page"], LISTING);
        restored.record_success("beike", 0, 1);
        assert!(restored.get_entry_json("beike")["verification_page"].is_null());

        telemetry.record_error("beike", &HttpError::Blocked("HTTP 429".into()), 1);
        assert!(telemetry.get_entry_json("beike")["verification_page"].is_null());
        telemetry.record_error("beike", &captcha, 1);
        telemetry.reset_source_state("beike");
        assert!(telemetry.export_json()["entries"]["beike"]["verification_page"].is_null());
        telemetry.record_error("fang", &captcha, 1);
        assert!(telemetry.get_entry_json("fang")["verification_page"].is_null());
    }

    #[test]
    fn legacy_telemetry_load_validates_links_and_discards_stale_metadata() {
        let telemetry = SourceHealthRegistry::new();
        let mut saved = json!({
            "entries": {"beike": {"source_id":"beike", "state":"circuit_open", "last_error": OLD_ERROR}},
            "alerts": [],
            "updated_at": ""
        });
        telemetry.load_json(&saved);
        assert_eq!(telemetry.get_entry_json("beike")["verification_page"], LISTING);
        assert!(!telemetry.export_json().to_string().contains("ext=ignored"));
        saved["entries"]["beike"]["last_error_at"] = json!("2026-12-01T10:00:00");
        saved["entries"]["beike"]["last_ok_at"] = json!("2026-12-01T10:01:00");
        telemetry.load_json(&saved);
        assert!(telemetry.get_entry_json("beike")["verification_page"].is_null());
        for invalid in [json!("https://example.org/ershoufang/"), json!(123), Value::Null] {
            saved["entries"]["beike"]["verification_page"] = invalid;
            telemetry.load_json(&saved);
            let info = telemetry.get_entry_json("beike");
            assert_eq!(info["state"], "circuit_open");
            assert!(info["verification_page"].is_null());
        }
        saved["entries"]["beike"]["verification_page"] = json!(LISTING);
        saved["entries"]["beike"]["state"] = json!("healthy");
        telemetry.load_json(&saved);
        assert!(telemetry.get_entry_json("beike")["verification_page"].is_null());

        let truncated = "SourceBlocked: Source gated by anti-bot/CAPTCHA/rate-limit (status=200, url=https://hip.ke.com/captcha?ext=ignored…";
        saved["entries"]["beike"]["last_error"] = json!(truncated);
        saved["entries"]["fang"] =
            json!({"source_id": "fang", "state": "healthy", "last_error": "503"});
        telemetry.load_json(&saved);
        assert!(!telemetry.get_entry_json("beike")["last_error"]
            .as_str()
            .unwrap()
            .contains("ext="));
        assert_eq!(telemetry.get_entry_json("fang")["last_error"], "503");
    }
}
