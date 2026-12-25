use super::telemetry::{lock_or_recover, HealthState, SourceAlert};
use super::{
    is_known_source, panic_payload_message, source_tier, SourceConfig, SourceManager, SOURCE_SPECS,
};
use crate::analytics::filter_and_flag_listings;
use crate::cities::{resolve_city, CityInfo};
use crate::http_client::HttpError;
use crate::models::{
    source_display_name, BenchmarkInfo, Community, LianjiaSupplyInfo, ListingRecord,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const FIVE8_ANON_BATCH_BUDGET: usize = 6;
const FIVE8_AUTH_BATCH_BUDGET: usize = 18;

#[derive(Debug, Clone, Serialize)]
pub(crate) struct PlatformProgress {
    pub(crate) source_id: String,
    pub(crate) name: String,
    pub(crate) state: String,
    pub(crate) completed: usize,
    pub(crate) total: usize,
    pub(crate) ok: usize,
    pub(crate) errors: usize,
    pub(crate) current_item: String,
}

#[derive(Debug, Clone)]
pub struct SingleFetchRecord {
    pub listings: Vec<ListingRecord>,
    pub elapsed_ms: u64,
    pub raw_meta: Value,
    pub error: Option<String>,
    pub error_kind: Option<String>,
}

type SaleTaskKey = (String, String, String, String);
type RentTaskKey = (String, String, String);
type BenchmarkTaskKey = (String, String, String, String);
type LianjiaTaskKey = (String, String);

#[derive(Default)]
pub struct RawSourcePool {
    pub sales: HashMap<SaleTaskKey, SingleFetchRecord>,
    pub rents: HashMap<RentTaskKey, SingleFetchRecord>,
    benchmarks: HashMap<BenchmarkTaskKey, Option<BenchmarkInfo>>,
    lianjia: HashMap<LianjiaTaskKey, Option<LianjiaSupplyInfo>>,
}

#[derive(Clone)]
enum PlatformTask {
    Sale {
        key: SaleTaskKey,
        city_info: Option<CityInfo>,
        min_area: Option<f64>,
        max_area: Option<f64>,
        label: String,
    },
    Rent {
        key: RentTaskKey,
        city_info: Option<CityInfo>,
        label: String,
    },
    Benchmark {
        key: BenchmarkTaskKey,
        city_info: Option<CityInfo>,
        label: String,
    },
    Lianjia {
        key: LianjiaTaskKey,
        city_info: Option<CityInfo>,
        label: String,
    },
}

impl PlatformTask {
    fn label(&self) -> &str {
        match self {
            PlatformTask::Sale { label, .. }
            | PlatformTask::Rent { label, .. }
            | PlatformTask::Benchmark { label, .. }
            | PlatformTask::Lianjia { label, .. } => label,
        }
    }
}

pub struct ChannelFetchOutcome {
    pub listings: Vec<ListingRecord>,
    pub sources_used: Vec<String>,
    pub errors: Vec<String>,
    pub meta: Value,
}

struct ChannelAssembleArgs<'a> {
    plan: &'a [String],
    initial_merge_n: usize,
    strategy: &'a str,
    target_min: usize,
    comm: &'a Community,
    listing_type: &'a str,
}

pub struct CommunityAssembledData {
    pub strategy: String,
    pub sale: ChannelFetchOutcome,
    pub rent: ChannelFetchOutcome,
    pub benchmark: Option<BenchmarkInfo>,
    pub lianjia: Option<LianjiaSupplyInfo>,
}

fn sale_area_key(src_id: &str, min_area: Option<f64>, max_area: Option<f64>) -> String {
    if src_id == "fang" {
        format!("{:?}_{:?}", min_area, max_area)
    } else {
        "all".to_string()
    }
}

fn source_keyword<'a>(src_id: &str, comm: &'a Community) -> &'a str {
    // Older selections saved the search prefix even when the user chose a specific
    // neighborhood. Xingfuli only fetches the first two suggestions for a query.
    let query = comm.search_keyword.trim();
    if matches!(src_id, "xingfuli" | "lianjia_beike") && !query.is_empty() {
        if let [name] = comm.match_keywords.as_slice() {
            let name = name.trim();
            if name == comm.display_name.trim() && name.starts_with(query) {
                return name;
            }
        }
    }
    &comm.search_keyword
}

fn sale_task_key(src_id: &str, comm: &Community) -> SaleTaskKey {
    (
        src_id.into(),
        comm.city_code.clone(),
        source_keyword(src_id, comm).into(),
        sale_area_key(src_id, comm.min_area, comm.max_area),
    )
}

fn rent_task_key(src_id: &str, comm: &Community) -> RentTaskKey {
    (
        src_id.into(),
        comm.city_code.clone(),
        source_keyword(src_id, comm).into(),
    )
}

fn lianjia_task_key(comm: &Community) -> LianjiaTaskKey {
    (comm.city_code.clone(), source_keyword("lianjia_beike", comm).into())
}

fn benchmark_task_key(src_id: &str, comm: &Community) -> BenchmarkTaskKey {
    (
        src_id.into(),
        comm.city_code.clone(),
        comm.fang_newcode.clone(),
        source_keyword(src_id, comm).into(),
    )
}

fn count_matched_eligible(
    listings: &[ListingRecord],
    community: &Community,
    listing_type: &str,
) -> usize {
    let (_, clean, _) = filter_and_flag_listings(listings.to_vec(), community, listing_type);
    clean.len()
}

enum SkipKind {
    BudgetCapped,
    Cooldown,
}

fn record_skipped_task(
    local_pool: &mut RawSourcePool,
    pm: &Mutex<BTreeMap<String, PlatformProgress>>,
    src_id: &str,
    task: PlatformTask,
    kind: SkipKind,
    msg: String,
) {
    let (skip_kind, progress_state, count_error) = match kind {
        SkipKind::BudgetCapped => ("budget_capped", HealthState::Degraded.as_str(), false),
        SkipKind::Cooldown => ("cooldown", HealthState::CircuitOpen.as_str(), true),
    };
    let make_rec = || SingleFetchRecord {
        listings: Vec::new(),
        elapsed_ms: 0,
        raw_meta: json!({"skipped": skip_kind}),
        error: Some(msg.clone()),
        error_kind: Some(skip_kind.to_string()),
    };
    match task {
        PlatformTask::Sale { key, .. } => {
            local_pool.sales.insert(key, make_rec());
        }
        PlatformTask::Rent { key, .. } => {
            local_pool.rents.insert(key, make_rec());
        }
        PlatformTask::Benchmark { key, .. } => {
            local_pool.benchmarks.insert(key, None);
        }
        PlatformTask::Lianjia { .. } => {}
    }
    let mut g = lock_or_recover(pm);
    if let Some(p) = g.get_mut(src_id) {
        p.completed += 1;
        if count_error {
            p.errors += 1;
        }
        p.state = progress_state.to_string();
    }
}

impl SourceManager {
    fn record_listing_fetch_outcome(
        &self,
        src_id: &str,
        res: Result<(Vec<ListingRecord>, Value), HttpError>,
        ms: u64,
        partial_58_msg: &str,
        pm: &Mutex<BTreeMap<String, PlatformProgress>>,
    ) -> SingleFetchRecord {
        match res {
            Ok((recs, raw_meta)) => {
                self.telemetry.record_success(src_id, recs.len(), ms);
                let mut g = lock_or_recover(pm);
                if let Some(p) = g.get_mut(src_id) {
                    p.completed += 1;
                    p.ok += 1;
                }
                SingleFetchRecord {
                    listings: recs,
                    elapsed_ms: ms,
                    raw_meta,
                    error: None,
                    error_kind: None,
                }
            }
            Err(e) => {
                let kind = match &e {
                    HttpError::Blocked(_) => "blocked",
                    HttpError::AuthRequired(_) => HealthState::NeedsCookie.as_str(),
                    HttpError::Other(_) => "error",
                };
                let partial_58_block = matches!(&e, HttpError::Blocked(_))
                    && ((src_id == "anjuke" && !self.anjuke.is_blocked())
                        || (src_id == "wuba" && !self.wuba.is_blocked()));
                let alert = if partial_58_block {
                    self.telemetry
                        .record_degraded(src_id, HealthState::Degraded.as_str(), partial_58_msg)
                } else {
                    self.telemetry.record_error(src_id, &e, ms)
                };
                let mut g = lock_or_recover(pm);
                if let Some(p) = g.get_mut(src_id) {
                    p.completed += 1;
                    p.errors += 1;
                    p.state = match alert.kind.as_str() {
                        "blocked" | "error_breaker" => HealthState::CircuitOpen.as_str(),
                        "needs_cookie" => HealthState::NeedsCookie.as_str(),
                        _ => HealthState::Degraded.as_str(),
                    }
                    .to_string();
                }
                SingleFetchRecord {
                    listings: Vec::new(),
                    elapsed_ms: ms,
                    raw_meta: json!({}),
                    error: Some(e.to_string()),
                    error_kind: Some(kind.to_string()),
                }
            }
        }
    }

    fn run_platform_wave<F>(
        &self,
        wave_label: &str,
        queues: BTreeMap<String, Vec<PlatformTask>>,
        pool: &mut RawSourcePool,
        five8_budget_used: &mut usize,
        on_progress: &F,
    ) where
        F: Fn(&str, Vec<PlatformProgress>, Vec<SourceAlert>) + Send + Sync,
    {
        if queues.is_empty() {
            return;
        }

        let initial_progress: BTreeMap<String, PlatformProgress> = queues
            .iter()
            .map(|(src_id, tasks)| {
                (
                    src_id.clone(),
                    PlatformProgress {
                        source_id: src_id.clone(),
                        name: source_display_name(src_id).to_string(),
                        state: "queued".to_string(),
                        completed: 0,
                        total: tasks.len(),
                        ok: 0,
                        errors: 0,
                        current_item: String::new(),
                    },
                )
            })
            .collect();

        let progress_map = Arc::new(Mutex::new(initial_progress));
        let emit_progress = |pm: &Arc<Mutex<BTreeMap<String, PlatformProgress>>>| {
            let snap: Vec<PlatformProgress> = lock_or_recover(pm).values().cloned().collect();
            on_progress(wave_label, snap, self.telemetry.recent_alerts(12));
        };
        emit_progress(&progress_map);

        let five8_limit = if self.http.has_platform_cookie("anjuke")
            || self.http.has_platform_cookie("wuba")
        {
            FIVE8_AUTH_BATCH_BUDGET
        } else {
            FIVE8_ANON_BATCH_BUDGET
        };
        let five8_counter = Arc::new(Mutex::new(*five8_budget_used));

        let lane_outputs: Vec<RawSourcePool> = std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for (src_id, tasks) in queues {
                let pm = Arc::clone(&progress_map);
                let f8_cnt = Arc::clone(&five8_counter);
                let src_for_join = src_id.clone();
                let handle = scope.spawn(move || {
                    let mut local_pool = RawSourcePool::default();
                    let mut fang_zu_degraded_noted = false;

                    for task in tasks {
                        let item_label = task.label().to_string();
                        {
                            let mut g = lock_or_recover(&pm);
                            if let Some(p) = g.get_mut(&src_id) {
                                p.state = "running".to_string();
                                p.current_item = item_label.clone();
                            }
                        }
                        emit_progress(&pm);

                        if src_id == "lianjia_beike" {
                            if let PlatformTask::Lianjia { key, city_info, .. } = task {
                                let t0 = Instant::now();
                                let res = self
                                    .lianjia
                                    .fetch_supply_info(city_info.as_ref(), &key.1);
                                let ms = t0.elapsed().as_millis() as u64;
                                self.telemetry.record_success(
                                    "lianjia_beike",
                                    usize::from(res.is_some()),
                                    ms,
                                );
                                let ok_inc = usize::from(res.is_some());
                                local_pool.lianjia.insert(key, res);
                                let mut g = lock_or_recover(&pm);
                                if let Some(p) = g.get_mut(&src_id) {
                                    p.completed += 1;
                                    p.ok += ok_inc;
                                }
                            }
                            emit_progress(&pm);
                            continue;
                        }

                        if src_id == "anjuke" || src_id == "wuba" {
                            let used_now = *lock_or_recover(&f8_cnt);
                            if used_now >= five8_limit {
                                let msg = format!(
                                    "58/安居客共享单批礼貌限额已满（{} 次），自动跳过防频控",
                                    five8_limit
                                );
                                self.telemetry
                                    .record_degraded(&src_id, "budget_capped", &msg);
                                record_skipped_task(
                                    &mut local_pool,
                                    &pm,
                                    &src_id,
                                    task,
                                    SkipKind::BudgetCapped,
                                    msg,
                                );
                                emit_progress(&pm);
                                continue;
                            }
                        }

                        match self.telemetry.can_attempt(&src_id) {
                            Err(cd_msg) => {
                                record_skipped_task(
                                    &mut local_pool,
                                    &pm,
                                    &src_id,
                                    task,
                                    SkipKind::Cooldown,
                                    cd_msg,
                                );
                                emit_progress(&pm);
                                continue;
                            }
                            Ok(true) => {
                                self.reset_collector_breaker(&src_id);
                            }
                            Ok(false) => {}
                        }

                        if src_id == "anjuke" || src_id == "wuba" {
                            *lock_or_recover(&f8_cnt) += 1;
                        }

                        let t0 = Instant::now();
                        match task {
                            PlatformTask::Sale {
                                key,
                                city_info,
                                min_area,
                                max_area,
                                ..
                            } => {
                                let res = match src_id.as_str() {
                                    "fang" => self.fang.fetch_sale_listings(
                                        &key.1, &key.2, min_area, max_area,
                                    ),
                                    "xingfuli" => self.xingfuli.fetch_sale_listings(&key.1, &key.2),
                                    "917fc" => {
                                        match city_info.as_ref().and_then(|c| c.fc917_code.as_deref()) {
                                            Some(code) => {
                                                self.fc917.fetch_sale_listings(code, &key.2)
                                            }
                                            None => Ok((
                                                Vec::new(),
                                                json!({"skipped": "unsupported_city"}),
                                            )),
                                        }
                                    }
                                    "5i5j" => {
                                        match city_info.as_ref().and_then(|c| c.code_5i5j.as_deref()) {
                                            Some(code) => {
                                                self.wiwj.fetch_sale_listings(code, &key.2)
                                            }
                                            None => Ok((
                                                Vec::new(),
                                                json!({"skipped": "unsupported_city"}),
                                            )),
                                        }
                                    }
                                    "beike" => match city_info.as_ref() {
                                        Some(ci) => self.beike.fetch_sale_listings(ci, &key.2),
                                        None => {
                                            Ok((Vec::new(), json!({"skipped": "unsupported_city"})))
                                        }
                                    },
                                    "anjuke" => {
                                        let acode = city_info
                                            .as_ref()
                                            .map(|c| c.effective_anjuke_code())
                                            .unwrap_or(&key.1);
                                        self.anjuke.fetch_sale_listings(acode, &key.2)
                                    }
                                    "wuba" => self.wuba.fetch_sale_listings(&key.1, &key.2),
                                    _ => Ok((Vec::new(), json!({}))),
                                };
                                let ms = t0.elapsed().as_millis() as u64;
                                let rec = self.record_listing_fetch_outcome(
                                    &src_id,
                                    res,
                                    ms,
                                    "售房端触发人机验证已自动隔离，租房端继续正常采集（配置本机 Cookie 可提升售房通过率）",
                                    &pm,
                                );
                                local_pool.sales.insert(key, rec);
                            }
                            PlatformTask::Rent { key, city_info, .. } => {
                                let res = match src_id.as_str() {
                                    "fang" => self.fang.fetch_rent_listings(&key.1, &key.2),
                                    "xingfuli" => self.xingfuli.fetch_rent_listings(&key.1, &key.2),
                                    "917fc" => {
                                        match city_info.as_ref().and_then(|c| c.fc917_code.as_deref()) {
                                            Some(code) => {
                                                self.fc917.fetch_rent_listings(code, &key.2)
                                            }
                                            None => Ok((
                                                Vec::new(),
                                                json!({"skipped": "unsupported_city"}),
                                            )),
                                        }
                                    }
                                    "5i5j" => {
                                        match city_info.as_ref().and_then(|c| c.code_5i5j.as_deref()) {
                                            Some(code) => {
                                                self.wiwj.fetch_rent_listings(code, &key.2)
                                            }
                                            None => Ok((
                                                Vec::new(),
                                                json!({"skipped": "unsupported_city"}),
                                            )),
                                        }
                                    }
                                    "beike" => match city_info.as_ref() {
                                        Some(ci) => self.beike.fetch_rent_listings(ci, &key.2),
                                        None => {
                                            Ok((Vec::new(), json!({"skipped": "unsupported_city"})))
                                        }
                                    },
                                    "anjuke" => {
                                        let acode = city_info
                                            .as_ref()
                                            .map(|c| c.effective_anjuke_code())
                                            .unwrap_or(&key.1);
                                        self.anjuke.fetch_rent_listings(acode, &key.2)
                                    }
                                    "wuba" => self.wuba.fetch_rent_listings(&key.1, &key.2),
                                    _ => Ok((Vec::new(), json!({}))),
                                };
                                let ms = t0.elapsed().as_millis() as u64;
                                if src_id == "fang"
                                    && self.fang.is_zu_pc_blocked()
                                    && !fang_zu_degraded_noted
                                {
                                    fang_zu_degraded_noted = true;
                                    self.telemetry.record_degraded(
                                        "fang",
                                        HealthState::Degraded.as_str(),
                                        "PC 租房端限流，已自动降级移动端 m.fang.com/zf 采集",
                                    );
                                }
                                let rec = self.record_listing_fetch_outcome(
                                    &src_id,
                                    res,
                                    ms,
                                    "租房端触发人机验证已自动隔离，二手房端继续正常采集（配置本机 Cookie 可提升通过率）",
                                    &pm,
                                );
                                local_pool.rents.insert(key, rec);
                            }
                            PlatformTask::Benchmark { key, city_info, .. } => {
                                let res = match src_id.as_str() {
                                    "fang" => self.fang.fetch_benchmark(&key.1, &key.2),
                                    "xingfuli" => self.xingfuli.fetch_benchmark(&key.1, &key.3),
                                    "917fc" => {
                                        match city_info.as_ref().and_then(|c| c.fc917_code.as_deref()) {
                                            Some(code) => self.fc917.fetch_benchmark(code, &key.3),
                                            None => Ok(None),
                                        }
                                    }
                                    "5i5j" => {
                                        match city_info.as_ref().and_then(|c| c.code_5i5j.as_deref()) {
                                            Some(code) => self.wiwj.fetch_benchmark(code, &key.3),
                                            None => Ok(None),
                                        }
                                    }
                                    "beike" => match city_info.as_ref() {
                                        Some(ci) => self.beike.fetch_benchmark(ci, &key.3),
                                        None => Ok(None),
                                    },
                                    "anjuke" => {
                                        let acode = city_info
                                            .as_ref()
                                            .map(|c| c.effective_anjuke_code())
                                            .unwrap_or(&key.1);
                                        self.anjuke.fetch_benchmark(acode, &key.3)
                                    }
                                    "wuba" => self.wuba.fetch_benchmark(&key.1, &key.3),
                                    _ => Ok(None),
                                };
                                let ms = t0.elapsed().as_millis() as u64;
                                match res {
                                    Ok(bm) => {
                                        let has_val = bm
                                            .as_ref()
                                            .map(|b| {
                                                b.benchmark_price_sqm.is_some()
                                                    || !b.community_name.is_empty()
                                            })
                                            .unwrap_or(false);
                                        self.telemetry.record_success(
                                            &src_id,
                                            usize::from(has_val),
                                            ms,
                                        );
                                        local_pool.benchmarks.insert(key, bm);
                                        let mut g = lock_or_recover(&pm);
                                        if let Some(p) = g.get_mut(&src_id) {
                                            p.completed += 1;
                                            p.ok += 1;
                                        }
                                    }
                                    Err(e) => {
                                        let alert = self.telemetry.record_error(&src_id, &e, ms);
                                        local_pool.benchmarks.insert(key, None);
                                        let mut g = lock_or_recover(&pm);
                                        if let Some(p) = g.get_mut(&src_id) {
                                            p.completed += 1;
                                            p.errors += 1;
                                            if alert.kind == "blocked"
                                                || alert.kind == "error_breaker"
                                            {
                                                p.state = HealthState::CircuitOpen
                                                    .as_str()
                                                    .to_string();
                                            } else if alert.kind == "needs_cookie" {
                                                p.state = HealthState::NeedsCookie
                                                    .as_str()
                                                    .to_string();
                                            }
                                        }
                                    }
                                }
                            }
                            PlatformTask::Lianjia { .. } => {}
                        }
                        emit_progress(&pm);
                    }

                    {
                        let mut g = lock_or_recover(&pm);
                        if let Some(p) = g.get_mut(&src_id) {
                            p.current_item.clear();
                            if p.state == "running" || p.state == "queued" {
                                p.state = "done".to_string();
                            }
                        }
                    }
                    emit_progress(&pm);
                    local_pool
                });
                handles.push((src_for_join, handle));
            }

            handles
                .into_iter()
                .filter_map(|(src_id, h)| match h.join() {
                    Ok(lp) => Some(lp),
                    Err(payload) => {
                        let detail = panic_payload_message(payload.as_ref());
                        eprintln!("[sources] platform worker '{src_id}' panicked: {detail}");
                        self.telemetry.record_degraded(
                            &src_id,
                            "worker_panic",
                            &format!("平台采集线程异常中断：{detail}"),
                        );
                        {
                            let mut g = lock_or_recover(&progress_map);
                            if let Some(p) = g.get_mut(&src_id) {
                                p.current_item.clear();
                                p.errors += 1;
                                p.state = HealthState::Degraded.as_str().to_string();
                            }
                        }
                        emit_progress(&progress_map);
                        None
                    }
                })
                .collect()
        });

        *five8_budget_used = *lock_or_recover(&five8_counter);
        for lp in lane_outputs {
            pool.sales.extend(lp.sales);
            pool.rents.extend(lp.rents);
            pool.benchmarks.extend(lp.benchmarks);
            pool.lianjia.extend(lp.lianjia);
        }
    }

    pub(crate) fn fetch_batch_separated_with_budget<F>(
        &self,
        communities: &[Community],
        global_cfg: &SourceConfig,
        five8_budget_used: &mut usize,
        on_progress: F,
    ) -> RawSourcePool
    where
        F: Fn(&str, Vec<PlatformProgress>, Vec<SourceAlert>) + Send + Sync,
    {
        let mut pool = RawSourcePool::default();
        if communities.is_empty() {
            return pool;
        }

        struct CommPlan {
            city_info: Option<CityInfo>,
            strategy: String,
            plan: Vec<String>,
            wave0_n: usize,
        }

        let plans: Vec<CommPlan> = communities
            .iter()
            .map(|c| {
                let ci = resolve_city(&c.city).or_else(|| resolve_city(&c.city_code));
                let strategy = self.effective_strategy(global_cfg, &c.source_preference);
                let source_plan = self.plan_sources(global_cfg, &strategy, ci.as_ref());
                CommPlan {
                    city_info: ci,
                    strategy,
                    plan: source_plan.sources,
                    wave0_n: source_plan.initial_wave_len,
                }
            })
            .collect();

        {
            let mut queues: BTreeMap<String, Vec<PlatformTask>> = BTreeMap::new();
            let mut seen_sale: HashSet<SaleTaskKey> = HashSet::new();
            let mut seen_rent: HashSet<RentTaskKey> = HashSet::new();
            let mut seen_bm: HashSet<BenchmarkTaskKey> = HashSet::new();
            let mut seen_lj: HashSet<LianjiaTaskKey> = HashSet::new();

            for (comm, cp) in communities.iter().zip(plans.iter()) {
                let wave0_srcs: &[String] = &cp.plan[..cp.plan.len().min(cp.wave0_n)];
                for src_id in wave0_srcs {
                    let key = sale_task_key(src_id, comm);
                    if seen_sale.insert(key.clone()) {
                        queues
                            .entry(src_id.clone())
                            .or_default()
                            .push(PlatformTask::Sale {
                                key,
                                city_info: cp.city_info.clone(),
                                min_area: comm.min_area,
                                max_area: comm.max_area,
                                label: format!("售 · {}", comm.display_name),
                            });
                    }
                }

                for src_id in wave0_srcs {
                    let key = rent_task_key(src_id, comm);
                    if seen_rent.insert(key.clone()) {
                        queues
                            .entry(src_id.clone())
                            .or_default()
                            .push(PlatformTask::Rent {
                                key,
                                city_info: cp.city_info.clone(),
                                label: format!("租 · {}", comm.display_name),
                            });
                    }
                }

                if let Some(bm_src) = cp.plan.first() {
                    if !(bm_src == "fang" && comm.fang_newcode.is_empty()) {
                        let key = benchmark_task_key(bm_src, comm);
                        if seen_bm.insert(key.clone()) {
                            queues
                                .entry(bm_src.clone())
                                .or_default()
                                .push(PlatformTask::Benchmark {
                                    key,
                                    city_info: cp.city_info.clone(),
                                    label: format!("基准 · {}", comm.display_name),
                                });
                        }
                    }
                }

                let lj_key = lianjia_task_key(comm);
                if cp
                    .city_info
                    .as_ref()
                    .and_then(|c| c.lianjia_code.as_ref())
                    .is_some()
                    && seen_lj.insert(lj_key.clone())
                {
                    queues
                        .entry("lianjia_beike".to_string())
                        .or_default()
                        .push(PlatformTask::Lianjia {
                            key: lj_key,
                            city_info: cp.city_info.clone(),
                            label: format!("体量 · {}", comm.display_name),
                        });
                }
            }

            let wave_title = if plans.iter().any(|p| p.strategy == "multi_merge") {
                "分平台独立串行采集中（全源融合 · 零同站并发）"
            } else if plans.iter().any(|p| p.strategy == "core_first") {
                "第 1 轮：核心源（贝壳/幸福里）分平台串行采集中"
            } else {
                "第 1 轮：主源分平台串行采集中"
            };
            self.run_platform_wave(
                wave_title,
                queues,
                &mut pool,
                five8_budget_used,
                &on_progress,
            );
        }

        let target_min = global_cfg.min_samples_before_fallback;
        for wave_idx in 1..SOURCE_SPECS.len() {
            let mut queues: BTreeMap<String, Vec<PlatformTask>> = BTreeMap::new();
            let mut seen_sale: HashSet<SaleTaskKey> = HashSet::new();
            let mut seen_rent: HashSet<RentTaskKey> = HashSet::new();
            let mut seen_bm: HashSet<BenchmarkTaskKey> = HashSet::new();

            for (comm, cp) in communities.iter().zip(plans.iter()) {
                if wave_idx >= cp.plan.len() {
                    continue;
                }

                if wave_idx >= cp.wave0_n {
                    let mut acc: Vec<ListingRecord> = Vec::new();
                    let mut seen_ids = HashSet::new();
                    for prev_src in &cp.plan[..wave_idx] {
                        let k = sale_task_key(prev_src, comm);
                        if let Some(rec) = pool.sales.get(&k) {
                            for l in &rec.listings {
                                if seen_ids.insert(l.source_listing_id.clone()) {
                                    acc.push(l.clone());
                                }
                            }
                        }
                    }
                    if count_matched_eligible(&acc, comm, "sale") < target_min {
                        let next_src = &cp.plan[wave_idx];
                        let key = sale_task_key(next_src, comm);
                        if !pool.sales.contains_key(&key) && seen_sale.insert(key.clone()) {
                            queues
                                .entry(next_src.clone())
                                .or_default()
                                .push(PlatformTask::Sale {
                                    key,
                                    city_info: cp.city_info.clone(),
                                    min_area: comm.min_area,
                                    max_area: comm.max_area,
                                    label: format!("辅源售 · {}", comm.display_name),
                                });
                        }
                    }

                    let mut acc: Vec<ListingRecord> = Vec::new();
                    let mut seen_ids = HashSet::new();
                    for prev_src in &cp.plan[..wave_idx] {
                        let k = rent_task_key(prev_src, comm);
                        if let Some(rec) = pool.rents.get(&k) {
                            for l in &rec.listings {
                                if seen_ids.insert(l.source_listing_id.clone()) {
                                    acc.push(l.clone());
                                }
                            }
                        }
                    }
                    if count_matched_eligible(&acc, comm, "rent") < target_min {
                        let next_src = &cp.plan[wave_idx];
                        let key = rent_task_key(next_src, comm);
                        if !pool.rents.contains_key(&key) && seen_rent.insert(key.clone()) {
                            queues
                                .entry(next_src.clone())
                                .or_default()
                                .push(PlatformTask::Rent {
                                    key,
                                    city_info: cp.city_info.clone(),
                                    label: format!("辅源租 · {}", comm.display_name),
                                });
                        }
                    }
                }

                let has_bm = cp.plan[..wave_idx].iter().any(|prev_src| {
                    let k = benchmark_task_key(prev_src, comm);
                    pool.benchmarks
                        .get(&k)
                        .and_then(|o| o.as_ref())
                        .map(|b| {
                            b.benchmark_price_sqm.is_some()
                                || b.weekly_price_sqm.is_some()
                                || !b.community_name.is_empty()
                        })
                        .unwrap_or(false)
                });
                if !has_bm {
                    let next_src = &cp.plan[wave_idx];
                    if !(next_src == "fang" && comm.fang_newcode.is_empty()) {
                        let key = benchmark_task_key(next_src, comm);
                        if !pool.benchmarks.contains_key(&key) && seen_bm.insert(key.clone()) {
                            queues
                                .entry(next_src.clone())
                                .or_default()
                                .push(PlatformTask::Benchmark {
                                    key,
                                    city_info: cp.city_info.clone(),
                                    label: format!("辅源基准 · {}", comm.display_name),
                                });
                        }
                    }
                }
            }

            if queues.is_empty() {
                break;
            }
            let wave_title = format!("第 {} 轮：辅助源缺口自动补采中", wave_idx + 1);
            self.run_platform_wave(
                &wave_title,
                queues,
                &mut pool,
                five8_budget_used,
                &on_progress,
            );
        }

        pool
    }

    pub fn assemble_for_community(
        &self,
        pool: &RawSourcePool,
        comm: &Community,
        global_cfg: &SourceConfig,
    ) -> CommunityAssembledData {
        let city_info = resolve_city(&comm.city).or_else(|| resolve_city(&comm.city_code));
        let strategy = self.effective_strategy(global_cfg, &comm.source_preference);
        let target_min = global_cfg.min_samples_before_fallback;
        let source_plan = self.plan_sources(global_cfg, &strategy, city_info.as_ref());
        let plan = source_plan.sources;
        let wave0_n = source_plan.initial_wave_len;

        let sale = self.assemble_channel(
            ChannelAssembleArgs {
                plan: &plan,
                initial_merge_n: wave0_n,
                strategy: &strategy,
                target_min,
                comm,
                listing_type: "sale",
            },
            |src_id| {
                let k = sale_task_key(src_id, comm);
                pool.sales.get(&k)
            },
        );

        let rent = self.assemble_channel(
            ChannelAssembleArgs {
                plan: &plan,
                initial_merge_n: wave0_n,
                strategy: &strategy,
                target_min,
                comm,
                listing_type: "rent",
            },
            |src_id| {
                let k = rent_task_key(src_id, comm);
                pool.rents.get(&k)
            },
        );

        let mut benchmark: Option<BenchmarkInfo> = None;
        for src_id in &plan {
            let k = benchmark_task_key(src_id, comm);
            if let Some(Some(bm)) = pool.benchmarks.get(&k) {
                if bm.benchmark_price_sqm.is_some()
                    || bm.weekly_price_sqm.is_some()
                    || !bm.community_name.is_empty()
                {
                    benchmark = Some(bm.clone());
                    break;
                }
            }
        }

        let lj_key = lianjia_task_key(comm);
        let lianjia = pool.lianjia.get(&lj_key).cloned().flatten();

        CommunityAssembledData {
            strategy,
            sale,
            rent,
            benchmark,
            lianjia,
        }
    }

    fn assemble_channel<'a, G>(
        &self,
        args: ChannelAssembleArgs<'_>,
        lookup: G,
    ) -> ChannelFetchOutcome
    where
        G: Fn(&str) -> Option<&'a SingleFetchRecord>,
    {
        let ChannelAssembleArgs {
            plan,
            initial_merge_n,
            strategy,
            target_min,
            comm,
            listing_type,
        } = args;
        let mut all_listings: Vec<ListingRecord> = Vec::new();
        let mut seen_ids: HashSet<String> = HashSet::new();
        let mut sources_used: Vec<String> = Vec::new();
        let mut attempts: Vec<Value> = Vec::new();
        let mut errors: Vec<String> = Vec::new();
        let ch_cn = if listing_type == "sale" { "二手房" } else { "租房" };
        let merge_all = strategy == "multi_merge";

        for (idx, src_id) in plan.iter().enumerate() {
            let tier = source_tier(src_id);
            let Some(rec) = lookup(src_id) else {
                continue;
            };
            if let Some(ref err_msg) = rec.error {
                let kind = rec.error_kind.as_deref().unwrap_or("error");
                errors.push(format!(
                    "[{}] {ch_cn}异常: {err_msg}",
                    source_display_name(src_id)
                ));
                attempts.push(json!({
                    "source": src_id,
                    "source_label": source_display_name(src_id),
                    "tier": tier,
                    "status": kind,
                    "raw_count": 0,
                    "matched_valid": 0,
                    "elapsed_ms": rec.elapsed_ms,
                    "error": err_msg,
                }));
                continue;
            }

            let raw_n = rec.listings.len();
            let matched_n = count_matched_eligible(&rec.listings, comm, listing_type);
            let mut added = 0usize;
            for r in &rec.listings {
                if seen_ids.insert(r.source_listing_id.clone()) {
                    all_listings.push(r.clone());
                    added += 1;
                }
            }
            if added > 0 && matched_n > 0 && !sources_used.contains(src_id) {
                sources_used.push(src_id.clone());
            }
            attempts.push(json!({
                "source": src_id,
                "source_label": source_display_name(src_id),
                "tier": tier,
                "status": if matched_n > 0 { "ok" } else { "empty" },
                "raw_count": raw_n,
                "matched_valid": matched_n,
                "elapsed_ms": rec.elapsed_ms,
                "detail": rec.raw_meta,
            }));

            if !merge_all && (idx + 1) >= initial_merge_n {
                let total_matched = count_matched_eligible(&all_listings, comm, listing_type);
                if is_known_source(strategy) || total_matched >= target_min {
                    break;
                }
            }
        }

        let primary_label = sources_used
            .iter()
            .map(|s| source_display_name(s))
            .collect::<Vec<_>>()
            .join(" + ");

        let meta = json!({
            "strategy": strategy,
            "sources_used": sources_used,
            "source_label": if primary_label.is_empty() { "无有效源".to_string() } else { primary_label },
            "unique_fetched": all_listings.len(),
            "attempts": attempts,
        });

        ChannelFetchOutcome {
            listings: all_listings,
            sources_used,
            errors,
            meta,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xingfuli_disambiguates_selected_neighborhoods_sharing_a_search_prefix() {
        let mut comm: Community = serde_json::from_value(json!({
            "display_name": "世欧王庄一区", "province": "福建", "city": "福州",
            "city_code": "fz", "district": "晋安区", "search_keyword": "世欧王庄",
            "match_keywords": ["世欧王庄一区"]
        })).unwrap();
        let mut other = comm.clone();
        other.display_name = "世欧王庄四区".into();
        other.match_keywords = vec![other.display_name.clone()];

        assert_eq!(sale_task_key("xingfuli", &comm).2, "世欧王庄一区");
        assert_eq!(rent_task_key("xingfuli", &comm).2, "世欧王庄一区");
        assert_eq!(benchmark_task_key("xingfuli", &comm).3, "世欧王庄一区");
        assert_eq!(lianjia_task_key(&comm).1, "世欧王庄一区");
        assert_ne!(sale_task_key("xingfuli", &comm), sale_task_key("xingfuli", &other));
        assert_eq!(source_keyword("fang", &comm), "世欧王庄");

        comm.match_keywords.push(other.display_name);
        assert_eq!(source_keyword("xingfuli", &comm), "世欧王庄");
        comm.match_keywords = vec!["世欧王庄A区".into()];
        assert_eq!(source_keyword("xingfuli", &comm), "世欧王庄");
        comm.search_keyword = "自定义".into();
        comm.match_keywords = vec![comm.display_name.clone()];
        assert_eq!(source_keyword("xingfuli", &comm), "自定义");
    }
}
