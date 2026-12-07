use home_viewer_lib::analytics::compute_daily_snapshot;
use home_viewer_lib::config::AppPaths;
use home_viewer_lib::db::Database;
use home_viewer_lib::models::{BenchmarkInfo, DailySnapshot, LianjiaSupplyInfo, ListingRecord};
use home_viewer_lib::service::HomeViewerService;
use std::collections::HashMap;
use std::path::PathBuf;
use tempfile::tempdir;

fn live_db_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("data")
        .join("home_viewer.db")
}

/// Reset analytics-stage flags while preserving parser-stage flags (`foreclosure`, `shared_rent`)
/// so stored listings replay identically through `compute_daily_snapshot`.
fn reset_for_analytics_replay(mut rec: ListingRecord) -> ListingRecord {
    rec.is_outlier = false;
    if !matches!(rec.excluded_reason.as_str(), "foreclosure" | "shared_rent") {
        rec.excluded_reason.clear();
    }
    rec
}

fn check_opt_f64(
    field: &str,
    comm_name: &str,
    baseline: Option<f64>,
    replayed: Option<f64>,
    tol: f64,
    diffs: &mut Vec<String>,
) {
    match (baseline, replayed) {
        (None, None) => {}
        (Some(a), Some(b)) => {
            let delta = (a - b).abs();
            if delta > tol {
                diffs.push(format!(
                    "[{comm_name}] {field}: baseline={a} vs rust={b} (diff={delta:.6}, tol={tol})"
                ));
            }
        }
        (a, b) => {
            diffs.push(format!("[{comm_name}] {field}: baseline={a:?} vs rust={b:?}"));
        }
    }
}

/// Layer 1 Verification:
/// Deterministic offline replay of ALL 52 real compounds' stored listings from `data/home_viewer.db`
/// through the Rust analytics engine, compared field-by-field against the Python-computed snapshots.
#[test]
fn test_all_52_compounds_offline_replay_matches_python_baseline() {
    let db_path = live_db_path();
    if !db_path.exists() {
        eprintln!("Skipping replay parity test: {:?} not found", db_path);
        return;
    }

    let db = Database::open(&db_path).expect("open live db");
    let communities = db.list_communities(false).expect("list communities");
    assert!(!communities.is_empty());

    let mut exact_matches = 0usize;
    let mut minor_rounding_diffs: Vec<String> = Vec::new();
    let mut hard_diffs: Vec<String> = Vec::new();
    let mut total_checked = 0usize;

    for comm in &communities {
        let cid = comm.id.unwrap();
        let history = db.get_snapshots_history(cid, 1).unwrap();
        let Some(base) = history.last() else {
            continue;
        };
        total_checked += 1;

        let mut all_listings = db
            .get_listings_for_snapshot(cid, Some(&base.snapshot_date), None, true)
            .unwrap();
        // Restore original scrape/insertion order (id ASC) for deterministic dedup tie-breaking
        all_listings.sort_by_key(|r| r.id.unwrap_or(0));

        let sale_listings: Vec<ListingRecord> = all_listings
            .iter()
            .filter(|r| r.listing_type == "sale")
            .cloned()
            .map(reset_for_analytics_replay)
            .collect();
        let rent_listings: Vec<ListingRecord> = all_listings
            .iter()
            .filter(|r| r.listing_type == "rent")
            .cloned()
            .map(reset_for_analytics_replay)
            .collect();

        let bm: Option<BenchmarkInfo> = base
            .source_meta
            .get("benchmark")
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        let lj: Option<LianjiaSupplyInfo> = base
            .source_meta
            .get("lianjia")
            .and_then(|v| serde_json::from_value(v.clone()).ok());

        let (replayed, _) = compute_daily_snapshot(
            comm,
            &base.snapshot_date,
            &base.fetched_at,
            sale_listings,
            rent_listings,
            bm.as_ref(),
            lj.as_ref(),
            None,
        );

        let mut item_exact_diffs = Vec::new();
        let mut item_hard_diffs = Vec::new();

        // Integer & status exact checks
        if base.status != replayed.status {
            item_hard_diffs.push(format!(
                "[{}] status: baseline={} vs rust={}",
                comm.display_name, base.status, replayed.status
            ));
        }
        if base.sale_count_valid != replayed.sale_count_valid {
            item_hard_diffs.push(format!(
                "[{}] sale_count_valid: baseline={} vs rust={}",
                comm.display_name, base.sale_count_valid, replayed.sale_count_valid
            ));
        }
        if base.sale_count_deduped != replayed.sale_count_deduped {
            item_hard_diffs.push(format!(
                "[{}] sale_count_deduped: baseline={} vs rust={}",
                comm.display_name, base.sale_count_deduped, replayed.sale_count_deduped
            ));
        }
        if base.rent_count_valid != replayed.rent_count_valid {
            item_hard_diffs.push(format!(
                "[{}] rent_count_valid: baseline={} vs rust={}",
                comm.display_name, base.rent_count_valid, replayed.rent_count_valid
            ));
        }
        if base.rent_count_deduped != replayed.rent_count_deduped {
            item_hard_diffs.push(format!(
                "[{}] rent_count_deduped: baseline={} vs rust={}",
                comm.display_name, base.rent_count_deduped, replayed.rent_count_deduped
            ));
        }

        // Exact (tol=0.0) check for rounding diagnostics vs strict tolerance check (tol <= 1 ULP of round)
        let float_checks: &[(&str, Option<f64>, Option<f64>, f64)] = &[
            ("sale_unit_median", base.sale_unit_median, replayed.sale_unit_median, 0.11),
            ("sale_unit_mean_trimmed", base.sale_unit_mean_trimmed, replayed.sale_unit_mean_trimmed, 0.11),
            ("sale_unit_p25", base.sale_unit_p25, replayed.sale_unit_p25, 0.11),
            ("sale_unit_p75", base.sale_unit_p75, replayed.sale_unit_p75, 0.11),
            ("sale_total_median_wan", base.sale_total_median_wan, replayed.sale_total_median_wan, 0.011),
            ("sale_area_median", base.sale_area_median, replayed.sale_area_median, 0.011),
            ("rent_unit_median", base.rent_unit_median, replayed.rent_unit_median, 0.011),
            ("rent_unit_mean_trimmed", base.rent_unit_mean_trimmed, replayed.rent_unit_mean_trimmed, 0.011),
            ("rent_unit_p25", base.rent_unit_p25, replayed.rent_unit_p25, 0.011),
            ("rent_unit_p75", base.rent_unit_p75, replayed.rent_unit_p75, 0.011),
            ("rent_monthly_median", base.rent_monthly_median, replayed.rent_monthly_median, 0.11),
            ("rent_area_median", base.rent_area_median, replayed.rent_area_median, 0.011),
            ("annual_yield_pct", base.annual_yield_pct, replayed.annual_yield_pct, 0.002),
            ("annual_yield_trimmed_pct", base.annual_yield_trimmed_pct, replayed.annual_yield_trimmed_pct, 0.002),
            ("price_to_monthly_rent", base.price_to_monthly_rent, replayed.price_to_monthly_rent, 0.11),
            ("payback_years", base.payback_years, replayed.payback_years, 0.02),
            ("rent_to_sale_ratio_monthly", base.rent_to_sale_ratio_monthly, replayed.rent_to_sale_ratio_monthly, 0.000002),
            ("net_annual_yield_pct", base.net_annual_yield_pct, replayed.net_annual_yield_pct, 0.002),
            ("net_payback_years", base.net_payback_years, replayed.net_payback_years, 0.02),
            ("effective_sale_unit", base.effective_sale_unit, replayed.effective_sale_unit, 0.11),
            ("effective_net_rent_annual", base.effective_net_rent_annual, replayed.effective_net_rent_annual, 0.011),
        ];

        for &(field, b_val, r_val, tol) in float_checks {
            check_opt_f64(field, &comm.display_name, b_val, r_val, 1e-9, &mut item_exact_diffs);
            check_opt_f64(field, &comm.display_name, b_val, r_val, tol, &mut item_hard_diffs);
        }

        if item_exact_diffs.is_empty() && item_hard_diffs.is_empty() {
            exact_matches += 1;
        } else {
            minor_rounding_diffs.extend(item_exact_diffs);
            hard_diffs.extend(item_hard_diffs);
        }
    }

    println!(
        "\n=== Offline Replay Parity Summary ({total_checked} compounds) ==="
    );
    println!("Bit-exact matches across all 26 metrics: {exact_matches}/{total_checked}");
    if !minor_rounding_diffs.is_empty() {
        println!("Sub-ULP / tie-break diffs ({}):", minor_rounding_diffs.len());
        for d in minor_rounding_diffs.iter().take(30) {
            println!("  [minor] {d}");
        }
    }
    if !hard_diffs.is_empty() {
        println!("HARD DIFFS ({}):", hard_diffs.len());
        for d in &hard_diffs {
            println!("  [HARD] {d}");
        }
    }
    assert!(
        hard_diffs.is_empty() && minor_rounding_diffs.is_empty(),
        "Found {} hard and {} minor mismatches between Python baseline and Rust replay!",
        hard_diffs.len(),
        minor_rounding_diffs.len()
    );
    assert_eq!(exact_matches, total_checked);
}

/// Layer 2 Verification (Live Network — isolated temporary SQLite DB, never mutates live DB):
/// Scrapes representative communities spanning all 5 Fuzhou districts + apartment/residential/room-filter
/// tracks using the Rust live collector, and compares side-by-side against the Python baseline snapshots.
#[test]
#[ignore = "Live network parity check; run with `cargo test --test parity_tests -- --ignored --nocapture`"]
fn test_live_rust_collector_vs_python_baseline() {
    let db_path = live_db_path();
    let base_db = Database::open(&db_path).expect("open live baseline db");
    let all_comms = base_db.list_communities(false).unwrap();

    // 7 representative tracks covering ALL 5 Fuzhou districts + apartment 1R/2R + residential
    let target_names = [
        "中海寰宇公寓 · 1室单层 (≤65㎡)",
        "中海寰宇公寓 · 2室复式LOFT (≤65㎡)",
        "中海寰宇天下 · 普通住宅 (66-165㎡)",
        "新榕金城湾",
        "福机新苑",
        "凤湖新城",
        "岳峰新城",
    ];

    let tmp_dir = tempdir().unwrap();
    let tmp_db_path = tmp_dir.path().join("live_verify.db");
    let tmp_paths = AppPaths {
        root_dir: tmp_dir.path().to_path_buf(),
        data_dir: tmp_dir.path().to_path_buf(),
        db_path: tmp_db_path.clone(),
        log_dir: tmp_dir.path().join("logs"),
        frontend_dir: tmp_dir.path().join("frontend"),
        exe_path: tmp_dir.path().join("home-viewer.exe"),
    };
    let tmp_db = Database::open(&tmp_db_path).unwrap();
    let svc = HomeViewerService::from_db(tmp_db, tmp_paths);

    println!("\n=== Live Rust Collector vs Python Baseline (7 Representative Tracks across 5 Districts) ===");
    println!(
        "{:<34} | {:>5} | {:>16} | {:>16} | {:>15} | {:>15} | {:>11} | {:>13}",
        "楼盘 / 赛道", "区域", "毛租售比(前→后)", "净租售比(前→后)", "售单价(前→后)", "租单价(前→后)", "样本(售/租)", "ID重合(售/租)"
    );
    println!("{}", "-".repeat(148));

    let mut failures = Vec::new();
    let mut total_overlap = 0usize;
    let mut total_overlap_exact = 0usize;
    let mut enrichment_cutoff_shifts = 0usize;
    let mut overlap_mismatches = Vec::new();

    for name in target_names {
        let Some(orig_comm) = all_comms.iter().find(|c| c.display_name == name) else {
            failures.push(format!("Missing target community {name} in baseline DB"));
            continue;
        };
        let orig_cid = orig_comm.id.unwrap();
        let base_snap: DailySnapshot = base_db
            .get_snapshots_history(orig_cid, 1)
            .unwrap()
            .pop()
            .expect("baseline snapshot must exist");

        let mut cloned = orig_comm.clone();
        cloned.id = None;
        let created = svc.db.create_community(cloned).unwrap();
        let new_cid = created.id.unwrap();

        let sync_res = svc
            .sync_community(new_cid, true, Some(&base_snap.snapshot_date))
            .expect("rust live sync should succeed");
        let rust_snap: DailySnapshot = serde_json::from_value(sync_res["snapshot"].clone()).unwrap();

        // Compare raw parsed listings on overlapping source_listing_ids to verify HTML parser parity
        let base_listings = base_db
            .get_listings_for_snapshot(orig_cid, Some(&base_snap.snapshot_date), None, true)
            .unwrap();
        let rust_listings = svc
            .db
            .get_listings_for_snapshot(new_cid, Some(&base_snap.snapshot_date), None, true)
            .unwrap();

        let base_map: HashMap<(String, String), &ListingRecord> = base_listings
            .iter()
            .filter(|r| !r.source_listing_id.is_empty())
            .map(|r| ((r.listing_type.clone(), r.source_listing_id.clone()), r))
            .collect();

        let mut base_sale_n = 0usize;
        let mut base_rent_n = 0usize;
        let mut base_rent_enriched_n = 0usize;
        for r in &base_listings {
            if r.listing_type == "sale" {
                base_sale_n += 1;
            } else if r.listing_type == "rent" {
                base_rent_n += 1;
                if r.area_sqm.is_some() {
                    base_rent_enriched_n += 1;
                }
            }
        }

        let mut sale_overlap = 0usize;
        let mut rent_overlap = 0usize;
        let mut rent_enriched_overlap = 0usize;
        let opt_eq = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (None, None) => true,
            (Some(x), Some(y)) => (x - y).abs() < 1e-6,
            _ => false,
        };

        for rr in &rust_listings {
            if rr.source_listing_id.is_empty() {
                continue;
            }
            if let Some(br) = base_map.get(&(rr.listing_type.clone(), rr.source_listing_id.clone())) {
                if rr.listing_type == "sale" {
                    sale_overlap += 1;
                } else {
                    rent_overlap += 1;
                    if br.area_sqm.is_some() && rr.area_sqm.is_some() {
                        rent_enriched_overlap += 1;
                    }
                }
                total_overlap += 1;
                let core_fields_eq = opt_eq(br.total_price_wan, rr.total_price_wan)
                    && opt_eq(br.unit_price_sqm, rr.unit_price_sqm)
                    && opt_eq(br.monthly_rent, rr.monthly_rent)
                    && br.rooms == rr.rooms;
                let area_both_present = br.area_sqm.is_some() && rr.area_sqm.is_some();
                let area_cutoff_shift = rr.listing_type == "rent"
                    && (br.area_sqm.is_some() != rr.area_sqm.is_some());
                let exact = if area_both_present {
                    core_fields_eq
                        && opt_eq(br.area_sqm, rr.area_sqm)
                        && opt_eq(br.rent_per_sqm_month, rr.rent_per_sqm_month)
                } else if area_cutoff_shift {
                    // Mobile rent page-1 enriches top-16 areas only; when Fang rotates rank #16/#17,
                    // area transitions Some<->None while monthly_rent and rooms must still match exactly.
                    if core_fields_eq {
                        enrichment_cutoff_shifts += 1;
                    }
                    core_fields_eq
                } else {
                    core_fields_eq && opt_eq(br.area_sqm, rr.area_sqm)
                };
                if exact {
                    total_overlap_exact += 1;
                } else {
                    overlap_mismatches.push(format!(
                        "[{}] {} id={} area={:?}→{:?} total={:?}→{:?} unit={:?}→{:?} rent={:?}→{:?} rooms={}→{}",
                        orig_comm.display_name,
                        rr.listing_type,
                        rr.source_listing_id,
                        br.area_sqm,
                        rr.area_sqm,
                        br.total_price_wan,
                        rr.total_price_wan,
                        br.unit_price_sqm,
                        rr.unit_price_sqm,
                        br.monthly_rent,
                        rr.monthly_rent,
                        br.rooms,
                        rr.rooms
                    ));
                }
            }
        }

        let fmt_f = |v: Option<f64>, d: usize| -> String {
            match v {
                Some(x) => format!("{x:.d$}"),
                None => "—".to_string(),
            }
        };

        println!(
            "{:<34} | {:>5} | {:>7}% → {:>6}% | {:>7}% → {:>6}% | {:>6} → {:>6} | {:>6} → {:>6} | {}/{} → {}/{} | {}/{} · {}/{}",
            orig_comm.display_name,
            orig_comm.district,
            fmt_f(base_snap.annual_yield_pct, 2),
            fmt_f(rust_snap.annual_yield_pct, 2),
            fmt_f(base_snap.net_annual_yield_pct, 2),
            fmt_f(rust_snap.net_annual_yield_pct, 2),
            fmt_f(base_snap.sale_unit_median, 0),
            fmt_f(rust_snap.sale_unit_median, 0),
            fmt_f(base_snap.rent_unit_median, 2),
            fmt_f(rust_snap.rent_unit_median, 2),
            base_snap.sale_count_valid,
            base_snap.rent_count_valid,
            rust_snap.sale_count_valid,
            rust_snap.rent_count_valid,
            sale_overlap,
            base_sale_n,
            rent_overlap,
            base_rent_n,
        );

        if rust_snap.status != "ok" {
            failures.push(format!(
                "[{}] Rust live sync status={} (err={})",
                orig_comm.display_name, rust_snap.status, rust_snap.error_message
            ));
            continue;
        }
        if rust_snap.sale_count_valid == 0 || rust_snap.rent_count_valid == 0 {
            failures.push(format!(
                "[{}] Empty valid samples: sale={} rent={}",
                orig_comm.display_name, rust_snap.sale_count_valid, rust_snap.rent_count_valid
            ));
            continue;
        }

        if let (Some(bs), Some(rs)) = (base_snap.sale_unit_median, rust_snap.sale_unit_median) {
            let rel = (bs - rs).abs() / bs;
            if rel > 0.08 {
                failures.push(format!(
                    "[{}] sale_unit_median drifted {:.1}%: base={bs:.0} vs rust={rs:.0}",
                    orig_comm.display_name,
                    rel * 100.0
                ));
            }
        }

        // Adapt rent/yield band to overlapping *area-enriched* rent listings
        // (mobile fallback enriches top-16 areas; intraday rank rotation moves listings across #16/#17)
        let rent_overlap_ratio = if base_rent_enriched_n > 0 {
            rent_enriched_overlap as f64 / base_rent_enriched_n as f64
        } else {
            0.0
        };
        let (yield_tol, rent_tol) = if rent_overlap_ratio >= 0.5 {
            (0.35, 0.12)
        } else {
            (0.75, 0.25)
        };

        if let (Some(bg), Some(rg)) = (base_snap.annual_yield_pct, rust_snap.annual_yield_pct) {
            if (bg - rg).abs() > yield_tol {
                failures.push(format!(
                    "[{}] annual_yield_pct drifted beyond {yield_tol:.2}pp (enriched_rent_overlap={rent_enriched_overlap}/{base_rent_enriched_n}, raw={rent_overlap}/{base_rent_n}): base={bg:.2}% vs rust={rg:.2}%",
                    orig_comm.display_name
                ));
            }
        }
        if let (Some(br), Some(rr)) = (base_snap.rent_unit_median, rust_snap.rent_unit_median) {
            let rel = (br - rr).abs() / br;
            if rel > rent_tol {
                failures.push(format!(
                    "[{}] rent_unit_median drifted {:.1}% (enriched_rent_overlap={rent_enriched_overlap}/{base_rent_enriched_n}, raw={rent_overlap}/{base_rent_n}): base={br:.2} vs rust={rr:.2}",
                    orig_comm.display_name,
                    rel * 100.0
                ));
            }
        }
    }

    let parser_match_pct = if total_overlap > 0 {
        total_overlap_exact as f64 / total_overlap as f64 * 100.0
    } else {
        0.0
    };
    println!(
        "\n=== Overlapping Raw Listing Parser Parity: {total_overlap_exact}/{total_overlap} ({parser_match_pct:.2}%) exact ({enrichment_cutoff_shifts} mobile top-16 area cutoff shifts with identical rent/rooms) ==="
    );
    if !overlap_mismatches.is_empty() {
        println!("Listing-level diffs (e.g. live landlord price updates):");
        for m in &overlap_mismatches {
            println!("  {m}");
        }
    }
    assert!(total_overlap > 50, "Expected substantial listing overlap across 7 live compounds");
    assert!(
        parser_match_pct >= 98.0,
        "Overlapping raw listing parser match rate too low: {parser_match_pct:.2}%"
    );
    assert!(
        failures.is_empty(),
        "Live Rust vs Python baseline discrepancies:\n{}",
        failures.join("\n")
    );
}
