use crate::config::now_iso;
use crate::models::{Community, DailySnapshot, ListingRecord, SyncRunRecord};
use anyhow::{Context, Result};
use chrono::{Local, NaiveDateTime};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const SCHEMA_SQL: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS communities (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    display_name TEXT NOT NULL,
    province TEXT NOT NULL DEFAULT '',
    city TEXT NOT NULL,
    city_code TEXT NOT NULL,
    district TEXT NOT NULL DEFAULT '',
    search_keyword TEXT NOT NULL,
    fang_newcode TEXT NOT NULL DEFAULT '',
    source_preference TEXT NOT NULL DEFAULT '',
    match_keywords TEXT NOT NULL DEFAULT '[]',
    exclude_keywords TEXT NOT NULL DEFAULT '[]',
    property_segment TEXT NOT NULL DEFAULT 'all',
    min_area REAL,
    max_area REAL,
    room_counts TEXT NOT NULL DEFAULT '[]',
    title_include_keywords TEXT NOT NULL DEFAULT '[]',
    title_exclude_keywords TEXT NOT NULL DEFAULT '[]',
    dedup_similar INTEGER NOT NULL DEFAULT 1,
    sale_discount_pct REAL NOT NULL DEFAULT 5.0,
    vacancy_months REAL NOT NULL DEFAULT 0.5,
    annual_holding_cost_sqm REAL NOT NULL DEFAULT 12.0,
    tx_cost_pct REAL NOT NULL DEFAULT 3.0,
    enabled INTEGER NOT NULL DEFAULT 1,
    notes TEXT NOT NULL DEFAULT '',
    latitude REAL,
    longitude REAL,
    geo_source TEXT NOT NULL DEFAULT '',
    geo_address TEXT NOT NULL DEFAULT '',
    geo_bizcircle TEXT NOT NULL DEFAULT '',
    geo_updated_at TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS daily_snapshots (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    community_id INTEGER NOT NULL,
    snapshot_date TEXT NOT NULL,
    fetched_at TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'ok',
    error_message TEXT NOT NULL DEFAULT '',

    sale_count_raw INTEGER NOT NULL DEFAULT 0,
    sale_count_valid INTEGER NOT NULL DEFAULT 0,
    sale_count_deduped INTEGER NOT NULL DEFAULT 0,
    sale_unit_median REAL,
    sale_unit_mean_trimmed REAL,
    sale_unit_p25 REAL,
    sale_unit_p75 REAL,
    sale_total_median_wan REAL,
    sale_area_median REAL,

    fang_benchmark_price REAL,
    fang_benchmark_mom_pct REAL,
    fang_bizcircle_price REAL,

    rent_count_raw INTEGER NOT NULL DEFAULT 0,
    rent_count_valid INTEGER NOT NULL DEFAULT 0,
    rent_count_deduped INTEGER NOT NULL DEFAULT 0,
    rent_unit_median REAL,
    rent_unit_mean_trimmed REAL,
    rent_unit_p25 REAL,
    rent_unit_p75 REAL,
    rent_monthly_median REAL,
    rent_area_median REAL,

    lj_sale_count INTEGER,
    lj_rent_count INTEGER,
    lj_deal_count INTEGER,

    annual_yield_pct REAL,
    annual_yield_trimmed_pct REAL,
    price_to_monthly_rent REAL,
    payback_years REAL,
    rent_to_sale_ratio_monthly REAL,

    net_annual_yield_pct REAL,
    net_payback_years REAL,
    effective_sale_unit REAL,
    effective_net_rent_annual REAL,

    source_meta_json TEXT NOT NULL DEFAULT '{}',

    UNIQUE(community_id, snapshot_date),
    FOREIGN KEY(community_id) REFERENCES communities(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_snapshots_comm_date
    ON daily_snapshots(community_id, snapshot_date DESC);

CREATE TABLE IF NOT EXISTS listing_records (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    snapshot_id INTEGER NOT NULL,
    community_id INTEGER NOT NULL,
    snapshot_date TEXT NOT NULL,
    listing_type TEXT NOT NULL,
    source TEXT NOT NULL,
    source_listing_id TEXT NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    community_label TEXT NOT NULL DEFAULT '',
    area_sqm REAL,
    total_price_wan REAL,
    unit_price_sqm REAL,
    monthly_rent REAL,
    rent_per_sqm_month REAL,
    rooms TEXT NOT NULL DEFAULT '',
    orientation TEXT NOT NULL DEFAULT '',
    rent_mode TEXT NOT NULL DEFAULT '',
    is_outlier INTEGER NOT NULL DEFAULT 0,
    excluded_reason TEXT NOT NULL DEFAULT '',
    url TEXT NOT NULL DEFAULT '',
    captured_at TEXT NOT NULL,
    FOREIGN KEY(snapshot_id) REFERENCES daily_snapshots(id) ON DELETE CASCADE,
    FOREIGN KEY(community_id) REFERENCES communities(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_listings_snapshot
    ON listing_records(snapshot_id, listing_type);

CREATE INDEX IF NOT EXISTS idx_listings_comm_date
    ON listing_records(community_id, snapshot_date DESC, listing_type);

CREATE INDEX IF NOT EXISTS idx_listings_date_comm
    ON listing_records(snapshot_date DESC, community_id);

CREATE TABLE IF NOT EXISTS sync_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    started_at TEXT NOT NULL,
    finished_at TEXT,
    trigger_type TEXT NOT NULL DEFAULT 'manual',
    total_communities INTEGER NOT NULL DEFAULT 0,
    succeeded INTEGER NOT NULL DEFAULT 0,
    failed INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'running',
    summary_json TEXT NOT NULL DEFAULT '{}'
);

CREATE TABLE IF NOT EXISTS market_price_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    city_code TEXT NOT NULL,
    city TEXT NOT NULL,
    scope_name TEXT NOT NULL,
    month_ym TEXT NOT NULL,
    avg_price_sqm REAL NOT NULL,
    deal_count INTEGER,
    source TEXT NOT NULL DEFAULT 'fang_fangjia',
    source_label TEXT NOT NULL DEFAULT '',
    fetched_at TEXT NOT NULL,
    UNIQUE(city_code, scope_name, month_ym)
);

CREATE INDEX IF NOT EXISTS idx_market_hist_lookup
    ON market_price_history(city_code, scope_name, month_ym);

CREATE TABLE IF NOT EXISTS app_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS market_briefings (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    briefing_date TEXT NOT NULL,
    created_at TEXT NOT NULL,
    trigger_type TEXT NOT NULL DEFAULT 'manual',
    headline TEXT NOT NULL,
    alert_count INTEGER NOT NULL DEFAULT 0,
    summary_json TEXT NOT NULL DEFAULT '{}',
    delivery_status TEXT NOT NULL DEFAULT '{}'
);

CREATE INDEX IF NOT EXISTS idx_briefings_date
    ON market_briefings(created_at DESC);

CREATE TABLE IF NOT EXISTS city_boundaries (
    cache_key TEXT PRIMARY KEY,
    city TEXT NOT NULL,
    province TEXT NOT NULL DEFAULT '',
    adcode TEXT NOT NULL,
    level TEXT NOT NULL DEFAULT 'city',
    center_lng REAL,
    center_lat REAL,
    bbox_json TEXT NOT NULL DEFAULT '[]',
    geojson TEXT NOT NULL,
    fetched_at TEXT NOT NULL
);
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncRecoveryPolicy {
    StaleOnly,
    InterruptInteractiveAndStale,
}

pub struct BriefingInsert<'a> {
    pub briefing_date: &'a str,
    pub created_at: &'a str,
    pub trigger_type: &'a str,
    pub headline: &'a str,
    pub alert_count: usize,
    pub summary: &'a Value,
    pub delivery: &'a Value,
}

#[derive(Debug, Clone)]
pub struct Database {
    pub db_path: PathBuf,
}

impl Database {
    pub fn open<P: AsRef<Path>>(db_path: P) -> Result<Self> {
        let p = db_path.as_ref().to_path_buf();
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        let db = Self { db_path: p };
        db.init_db()?;
        Ok(db)
    }

    fn connect(&self) -> Result<Connection> {
        let conn = Connection::open(&self.db_path)
            .with_context(|| format!("Failed to open SQLite DB at {:?}", self.db_path))?;
        conn.busy_timeout(Duration::from_secs(30))?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        Ok(conn)
    }

    fn init_db(&self) -> Result<()> {
        let conn = self.connect()?;
        conn.execute_batch(SCHEMA_SQL)?;
        Self::run_migrations(&conn)?;
        Ok(())
    }

    fn run_migrations(conn: &Connection) -> Result<()> {
        let migrations: &[(&str, &[(&str, &str)])] = &[
            (
                "communities",
                &[
                    ("source_preference", "TEXT NOT NULL DEFAULT ''"),
                    ("room_counts", "TEXT NOT NULL DEFAULT '[]'"),
                    ("title_include_keywords", "TEXT NOT NULL DEFAULT '[]'"),
                    ("title_exclude_keywords", "TEXT NOT NULL DEFAULT '[]'"),
                    ("dedup_similar", "INTEGER NOT NULL DEFAULT 1"),
                    ("sale_discount_pct", "REAL NOT NULL DEFAULT 5.0"),
                    ("vacancy_months", "REAL NOT NULL DEFAULT 0.5"),
                    ("annual_holding_cost_sqm", "REAL NOT NULL DEFAULT 12.0"),
                    ("tx_cost_pct", "REAL NOT NULL DEFAULT 3.0"),
                    ("latitude", "REAL"),
                    ("longitude", "REAL"),
                    ("geo_source", "TEXT NOT NULL DEFAULT ''"),
                    ("geo_address", "TEXT NOT NULL DEFAULT ''"),
                    ("geo_bizcircle", "TEXT NOT NULL DEFAULT ''"),
                    ("geo_updated_at", "TEXT NOT NULL DEFAULT ''"),
                ],
            ),
            (
                "daily_snapshots",
                &[
                    ("sale_count_deduped", "INTEGER NOT NULL DEFAULT 0"),
                    ("rent_count_deduped", "INTEGER NOT NULL DEFAULT 0"),
                    ("net_annual_yield_pct", "REAL"),
                    ("net_payback_years", "REAL"),
                    ("effective_sale_unit", "REAL"),
                    ("effective_net_rent_annual", "REAL"),
                ],
            ),
        ];

        for (table, cols) in migrations {
            let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
            let existing: HashSet<String> = stmt
                .query_map([], |row| row.get::<_, String>(1))?
                .filter_map(|r| r.ok())
                .collect();
            for (col_name, col_def) in *cols {
                if !existing.contains(*col_name) {
                    conn.execute(&format!("ALTER TABLE {table} ADD COLUMN {col_name} {col_def}"), [])?;
                }
            }
        }
        Ok(())
    }

    fn row_to_community(row: &Row) -> rusqlite::Result<Community> {
        let parse_str_vec = |s: Option<String>| -> Vec<String> {
            s.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
        };
        let parse_int_vec = |s: Option<String>| -> Vec<i32> {
            s.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
        };
        Ok(Community {
            id: Some(row.get("id")?),
            display_name: row.get("display_name")?,
            province: row.get("province")?,
            city: row.get("city")?,
            city_code: row.get("city_code")?,
            district: row.get("district")?,
            search_keyword: row.get("search_keyword")?,
            fang_newcode: row.get("fang_newcode")?,
            source_preference: row
                .get::<_, Option<String>>("source_preference")
                .ok()
                .flatten()
                .unwrap_or_default(),
            match_keywords: parse_str_vec(row.get("match_keywords")?),
            exclude_keywords: parse_str_vec(row.get("exclude_keywords")?),
            property_segment: row.get("property_segment")?,
            min_area: row.get("min_area")?,
            max_area: row.get("max_area")?,
            room_counts: parse_int_vec(row.get("room_counts")?),
            title_include_keywords: parse_str_vec(row.get("title_include_keywords")?),
            title_exclude_keywords: parse_str_vec(row.get("title_exclude_keywords")?),
            dedup_similar: row.get::<_, i64>("dedup_similar")? != 0,
            sale_discount_pct: row.get("sale_discount_pct")?,
            vacancy_months: row.get("vacancy_months")?,
            annual_holding_cost_sqm: row.get("annual_holding_cost_sqm")?,
            tx_cost_pct: row.get("tx_cost_pct")?,
            enabled: row.get::<_, i64>("enabled")? != 0,
            notes: row.get("notes")?,
            latitude: row.get::<_, Option<f64>>("latitude").ok().flatten(),
            longitude: row.get::<_, Option<f64>>("longitude").ok().flatten(),
            geo_source: row
                .get::<_, Option<String>>("geo_source")
                .ok()
                .flatten()
                .unwrap_or_default(),
            geo_address: row
                .get::<_, Option<String>>("geo_address")
                .ok()
                .flatten()
                .unwrap_or_default(),
            geo_bizcircle: row
                .get::<_, Option<String>>("geo_bizcircle")
                .ok()
                .flatten()
                .unwrap_or_default(),
            geo_updated_at: row
                .get::<_, Option<String>>("geo_updated_at")
                .ok()
                .flatten()
                .unwrap_or_default(),
            created_at: row.get("created_at")?,
            updated_at: row.get("updated_at")?,
        })
    }

    pub fn create_community(&self, mut comm: Community) -> Result<Community> {
        let now = now_iso();
        let conn = self.connect()?;
        conn.execute(
            r#"
            INSERT INTO communities (
                display_name, province, city, city_code, district,
                search_keyword, fang_newcode, source_preference, match_keywords, exclude_keywords,
                property_segment, min_area, max_area,
                room_counts, title_include_keywords, title_exclude_keywords,
                dedup_similar, sale_discount_pct, vacancy_months,
                annual_holding_cost_sqm, tx_cost_pct,
                enabled, notes, latitude, longitude, geo_source, geo_address, geo_bizcircle, geo_updated_at,
                created_at, updated_at
            ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31)
            "#,
            params![
                comm.display_name,
                comm.province,
                comm.city,
                comm.city_code,
                comm.district,
                comm.search_keyword,
                comm.fang_newcode,
                comm.source_preference,
                serde_json::to_string(&comm.match_keywords)?,
                serde_json::to_string(&comm.exclude_keywords)?,
                comm.property_segment,
                comm.min_area,
                comm.max_area,
                serde_json::to_string(&comm.room_counts)?,
                serde_json::to_string(&comm.title_include_keywords)?,
                serde_json::to_string(&comm.title_exclude_keywords)?,
                if comm.dedup_similar { 1 } else { 0 },
                comm.sale_discount_pct,
                comm.vacancy_months,
                comm.annual_holding_cost_sqm,
                comm.tx_cost_pct,
                if comm.enabled { 1 } else { 0 },
                comm.notes,
                comm.latitude,
                comm.longitude,
                comm.geo_source,
                comm.geo_address,
                comm.geo_bizcircle,
                comm.geo_updated_at,
                now,
                now,
            ],
        )?;
        comm.id = Some(conn.last_insert_rowid());
        comm.created_at = now.clone();
        comm.updated_at = now;
        Ok(comm)
    }

    pub fn list_communities(&self, enabled_only: bool) -> Result<Vec<Community>> {
        let conn = self.connect()?;
        let sql = if enabled_only {
            "SELECT * FROM communities WHERE enabled = 1 ORDER BY id ASC"
        } else {
            "SELECT * FROM communities ORDER BY id ASC"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([], Self::row_to_community)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_community(&self, community_id: i64) -> Result<Option<Community>> {
        let conn = self.connect()?;
        conn.query_row(
            "SELECT * FROM communities WHERE id = ?1",
            params![community_id],
            Self::row_to_community,
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn update_community_record(&self, comm: &Community) -> Result<Option<Community>> {
        let Some(community_id) = comm.id else {
            return Ok(None);
        };
        let now = now_iso();
        let conn = self.connect()?;
        let affected = conn.execute(
            r#"
            UPDATE communities SET
                display_name=?1, province=?2, city=?3, city_code=?4, district=?5,
                search_keyword=?6, fang_newcode=?7, source_preference=?8, match_keywords=?9, exclude_keywords=?10,
                property_segment=?11, min_area=?12, max_area=?13,
                room_counts=?14, title_include_keywords=?15, title_exclude_keywords=?16,
                dedup_similar=?17, sale_discount_pct=?18, vacancy_months=?19,
                annual_holding_cost_sqm=?20, tx_cost_pct=?21,
                enabled=?22, notes=?23,
                latitude=?24, longitude=?25, geo_source=?26, geo_address=?27, geo_bizcircle=?28, geo_updated_at=?29,
                updated_at=?30
            WHERE id=?31
            "#,
            params![
                comm.display_name,
                comm.province,
                comm.city,
                comm.city_code,
                comm.district,
                comm.search_keyword,
                comm.fang_newcode,
                comm.source_preference,
                serde_json::to_string(&comm.match_keywords)?,
                serde_json::to_string(&comm.exclude_keywords)?,
                comm.property_segment,
                comm.min_area,
                comm.max_area,
                serde_json::to_string(&comm.room_counts)?,
                serde_json::to_string(&comm.title_include_keywords)?,
                serde_json::to_string(&comm.title_exclude_keywords)?,
                if comm.dedup_similar { 1 } else { 0 },
                comm.sale_discount_pct,
                comm.vacancy_months,
                comm.annual_holding_cost_sqm,
                comm.tx_cost_pct,
                if comm.enabled { 1 } else { 0 },
                comm.notes,
                comm.latitude,
                comm.longitude,
                comm.geo_source,
                comm.geo_address,
                comm.geo_bizcircle,
                comm.geo_updated_at,
                now,
                community_id,
            ],
        )?;
        if affected == 0 {
            return Ok(None);
        }
        self.get_community(community_id)
    }

    pub fn delete_community(&self, community_id: i64) -> Result<bool> {
        let conn = self.connect()?;
        let affected = conn.execute("DELETE FROM communities WHERE id = ?1", params![community_id])?;
        Ok(affected > 0)
    }

    fn row_to_snapshot(row: &Row) -> rusqlite::Result<DailySnapshot> {
        let meta_str: Option<String> = row.get("source_meta_json")?;
        let source_meta = meta_str
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_else(|| json!({}));
        Ok(DailySnapshot {
            id: Some(row.get("id")?),
            community_id: row.get("community_id")?,
            snapshot_date: row.get("snapshot_date")?,
            fetched_at: row.get("fetched_at")?,
            status: row.get("status")?,
            error_message: row.get("error_message")?,
            sale_count_raw: row.get("sale_count_raw")?,
            sale_count_valid: row.get("sale_count_valid")?,
            sale_count_deduped: row.get("sale_count_deduped")?,
            sale_unit_median: row.get("sale_unit_median")?,
            sale_unit_mean_trimmed: row.get("sale_unit_mean_trimmed")?,
            sale_unit_p25: row.get("sale_unit_p25")?,
            sale_unit_p75: row.get("sale_unit_p75")?,
            sale_total_median_wan: row.get("sale_total_median_wan")?,
            sale_area_median: row.get("sale_area_median")?,
            fang_benchmark_price: row.get("fang_benchmark_price")?,
            fang_benchmark_mom_pct: row.get("fang_benchmark_mom_pct")?,
            fang_bizcircle_price: row.get("fang_bizcircle_price")?,
            rent_count_raw: row.get("rent_count_raw")?,
            rent_count_valid: row.get("rent_count_valid")?,
            rent_count_deduped: row.get("rent_count_deduped")?,
            rent_unit_median: row.get("rent_unit_median")?,
            rent_unit_mean_trimmed: row.get("rent_unit_mean_trimmed")?,
            rent_unit_p25: row.get("rent_unit_p25")?,
            rent_unit_p75: row.get("rent_unit_p75")?,
            rent_monthly_median: row.get("rent_monthly_median")?,
            rent_area_median: row.get("rent_area_median")?,
            lj_sale_count: row.get("lj_sale_count")?,
            lj_rent_count: row.get("lj_rent_count")?,
            lj_deal_count: row.get("lj_deal_count")?,
            annual_yield_pct: row.get("annual_yield_pct")?,
            annual_yield_trimmed_pct: row.get("annual_yield_trimmed_pct")?,
            price_to_monthly_rent: row.get("price_to_monthly_rent")?,
            payback_years: row.get("payback_years")?,
            rent_to_sale_ratio_monthly: row.get("rent_to_sale_ratio_monthly")?,
            net_annual_yield_pct: row.get("net_annual_yield_pct")?,
            net_payback_years: row.get("net_payback_years")?,
            effective_sale_unit: row.get("effective_sale_unit")?,
            effective_net_rent_annual: row.get("effective_net_rent_annual")?,
            source_meta,
        })
    }

    pub fn save_snapshot(
        &self,
        mut snapshot: DailySnapshot,
        listings: &[ListingRecord],
    ) -> Result<DailySnapshot> {
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;

        let existing_id: Option<i64> = tx
            .query_row(
                "SELECT id FROM daily_snapshots WHERE community_id = ?1 AND snapshot_date = ?2",
                params![snapshot.community_id, snapshot.snapshot_date],
                |r| r.get(0),
            )
            .optional()?;

        let meta_str = serde_json::to_string(&snapshot.source_meta)?;
        let snap_id = if let Some(eid) = existing_id {
            tx.execute(
                r#"
                UPDATE daily_snapshots SET
                    fetched_at=?1, status=?2, error_message=?3,
                    sale_count_raw=?4, sale_count_valid=?5, sale_count_deduped=?6,
                    sale_unit_median=?7, sale_unit_mean_trimmed=?8, sale_unit_p25=?9, sale_unit_p75=?10,
                    sale_total_median_wan=?11, sale_area_median=?12,
                    fang_benchmark_price=?13, fang_benchmark_mom_pct=?14, fang_bizcircle_price=?15,
                    rent_count_raw=?16, rent_count_valid=?17, rent_count_deduped=?18,
                    rent_unit_median=?19, rent_unit_mean_trimmed=?20, rent_unit_p25=?21, rent_unit_p75=?22,
                    rent_monthly_median=?23, rent_area_median=?24,
                    lj_sale_count=?25, lj_rent_count=?26, lj_deal_count=?27,
                    annual_yield_pct=?28, annual_yield_trimmed_pct=?29,
                    price_to_monthly_rent=?30, payback_years=?31, rent_to_sale_ratio_monthly=?32,
                    net_annual_yield_pct=?33, net_payback_years=?34,
                    effective_sale_unit=?35, effective_net_rent_annual=?36,
                    source_meta_json=?37
                WHERE id=?38
                "#,
                params![
                    snapshot.fetched_at,
                    snapshot.status,
                    snapshot.error_message,
                    snapshot.sale_count_raw,
                    snapshot.sale_count_valid,
                    snapshot.sale_count_deduped,
                    snapshot.sale_unit_median,
                    snapshot.sale_unit_mean_trimmed,
                    snapshot.sale_unit_p25,
                    snapshot.sale_unit_p75,
                    snapshot.sale_total_median_wan,
                    snapshot.sale_area_median,
                    snapshot.fang_benchmark_price,
                    snapshot.fang_benchmark_mom_pct,
                    snapshot.fang_bizcircle_price,
                    snapshot.rent_count_raw,
                    snapshot.rent_count_valid,
                    snapshot.rent_count_deduped,
                    snapshot.rent_unit_median,
                    snapshot.rent_unit_mean_trimmed,
                    snapshot.rent_unit_p25,
                    snapshot.rent_unit_p75,
                    snapshot.rent_monthly_median,
                    snapshot.rent_area_median,
                    snapshot.lj_sale_count,
                    snapshot.lj_rent_count,
                    snapshot.lj_deal_count,
                    snapshot.annual_yield_pct,
                    snapshot.annual_yield_trimmed_pct,
                    snapshot.price_to_monthly_rent,
                    snapshot.payback_years,
                    snapshot.rent_to_sale_ratio_monthly,
                    snapshot.net_annual_yield_pct,
                    snapshot.net_payback_years,
                    snapshot.effective_sale_unit,
                    snapshot.effective_net_rent_annual,
                    meta_str,
                    eid,
                ],
            )?;
            tx.execute("DELETE FROM listing_records WHERE snapshot_id = ?1", params![eid])?;
            eid
        } else {
            tx.execute(
                r#"
                INSERT INTO daily_snapshots (
                    community_id, snapshot_date,
                    fetched_at, status, error_message,
                    sale_count_raw, sale_count_valid, sale_count_deduped,
                    sale_unit_median, sale_unit_mean_trimmed, sale_unit_p25, sale_unit_p75,
                    sale_total_median_wan, sale_area_median,
                    fang_benchmark_price, fang_benchmark_mom_pct, fang_bizcircle_price,
                    rent_count_raw, rent_count_valid, rent_count_deduped,
                    rent_unit_median, rent_unit_mean_trimmed, rent_unit_p25, rent_unit_p75,
                    rent_monthly_median, rent_area_median,
                    lj_sale_count, lj_rent_count, lj_deal_count,
                    annual_yield_pct, annual_yield_trimmed_pct,
                    price_to_monthly_rent, payback_years, rent_to_sale_ratio_monthly,
                    net_annual_yield_pct, net_payback_years,
                    effective_sale_unit, effective_net_rent_annual,
                    source_meta_json
                ) VALUES (
                    ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,
                    ?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32,?33,?34,?35,?36,?37,?38,?39
                )
                "#,
                params![
                    snapshot.community_id,
                    snapshot.snapshot_date,
                    snapshot.fetched_at,
                    snapshot.status,
                    snapshot.error_message,
                    snapshot.sale_count_raw,
                    snapshot.sale_count_valid,
                    snapshot.sale_count_deduped,
                    snapshot.sale_unit_median,
                    snapshot.sale_unit_mean_trimmed,
                    snapshot.sale_unit_p25,
                    snapshot.sale_unit_p75,
                    snapshot.sale_total_median_wan,
                    snapshot.sale_area_median,
                    snapshot.fang_benchmark_price,
                    snapshot.fang_benchmark_mom_pct,
                    snapshot.fang_bizcircle_price,
                    snapshot.rent_count_raw,
                    snapshot.rent_count_valid,
                    snapshot.rent_count_deduped,
                    snapshot.rent_unit_median,
                    snapshot.rent_unit_mean_trimmed,
                    snapshot.rent_unit_p25,
                    snapshot.rent_unit_p75,
                    snapshot.rent_monthly_median,
                    snapshot.rent_area_median,
                    snapshot.lj_sale_count,
                    snapshot.lj_rent_count,
                    snapshot.lj_deal_count,
                    snapshot.annual_yield_pct,
                    snapshot.annual_yield_trimmed_pct,
                    snapshot.price_to_monthly_rent,
                    snapshot.payback_years,
                    snapshot.rent_to_sale_ratio_monthly,
                    snapshot.net_annual_yield_pct,
                    snapshot.net_payback_years,
                    snapshot.effective_sale_unit,
                    snapshot.effective_net_rent_annual,
                    meta_str,
                ],
            )?;
            tx.last_insert_rowid()
        };

        snapshot.id = Some(snap_id);

        if !listings.is_empty() {
            let mut stmt = tx.prepare(
                r#"
                INSERT INTO listing_records (
                    snapshot_id, community_id, snapshot_date, listing_type, source,
                    source_listing_id, title, community_label, area_sqm, total_price_wan,
                    unit_price_sqm, monthly_rent, rent_per_sqm_month, rooms, orientation,
                    rent_mode, is_outlier, excluded_reason, url, captured_at
                ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)
                "#,
            )?;
            for rec in listings {
                let cap = if rec.captured_at.is_empty() {
                    &snapshot.fetched_at
                } else {
                    &rec.captured_at
                };
                stmt.execute(params![
                    snap_id,
                    snapshot.community_id,
                    snapshot.snapshot_date,
                    rec.listing_type,
                    rec.source,
                    rec.source_listing_id,
                    rec.title,
                    rec.community_label,
                    rec.area_sqm,
                    rec.total_price_wan,
                    rec.unit_price_sqm,
                    rec.monthly_rent,
                    rec.rent_per_sqm_month,
                    rec.rooms,
                    rec.orientation,
                    rec.rent_mode,
                    if rec.is_outlier { 1 } else { 0 },
                    rec.excluded_reason,
                    rec.url,
                    cap,
                ])?;
            }
        }

        tx.commit()?;
        Ok(snapshot)
    }

    pub fn update_snapshot_net_metrics(
        &self,
        snapshot_id: i64,
        net_annual_yield_pct: Option<f64>,
        net_payback_years: Option<f64>,
        effective_sale_unit: Option<f64>,
        effective_net_rent_annual: Option<f64>,
    ) -> Result<()> {
        let conn = self.connect()?;
        conn.execute(
            r#"
            UPDATE daily_snapshots
            SET net_annual_yield_pct = ?1, net_payback_years = ?2,
                effective_sale_unit = ?3, effective_net_rent_annual = ?4
            WHERE id = ?5
            "#,
            params![
                net_annual_yield_pct,
                net_payback_years,
                effective_sale_unit,
                effective_net_rent_annual,
                snapshot_id,
            ],
        )?;
        Ok(())
    }

    pub fn get_snapshot(&self, community_id: i64, snapshot_date: &str) -> Result<Option<DailySnapshot>> {
        let conn = self.connect()?;
        conn.query_row(
            "SELECT * FROM daily_snapshots WHERE community_id = ?1 AND snapshot_date = ?2",
            params![community_id, snapshot_date],
            Self::row_to_snapshot,
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn get_snapshots_history(&self, community_id: i64, days: i64) -> Result<Vec<DailySnapshot>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            r#"
            SELECT * FROM (
                SELECT * FROM daily_snapshots
                WHERE community_id = ?1
                ORDER BY snapshot_date DESC
                LIMIT ?2
            ) sub
            ORDER BY snapshot_date ASC
            "#,
        )?;
        let rows = stmt.query_map(params![community_id, days], Self::row_to_snapshot)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    fn row_to_listing(row: &Row) -> rusqlite::Result<ListingRecord> {
        Ok(ListingRecord {
            id: Some(row.get("id")?),
            snapshot_id: Some(row.get("snapshot_id")?),
            community_id: Some(row.get("community_id")?),
            snapshot_date: Some(row.get("snapshot_date")?),
            listing_type: row.get("listing_type")?,
            source: row.get("source")?,
            source_listing_id: row.get("source_listing_id")?,
            title: row.get("title")?,
            community_label: row.get("community_label")?,
            area_sqm: row.get("area_sqm")?,
            total_price_wan: row.get("total_price_wan")?,
            unit_price_sqm: row.get("unit_price_sqm")?,
            monthly_rent: row.get("monthly_rent")?,
            rent_per_sqm_month: row.get("rent_per_sqm_month")?,
            rooms: row.get("rooms")?,
            orientation: row.get("orientation")?,
            rent_mode: row.get("rent_mode")?,
            is_outlier: row.get::<_, i64>("is_outlier")? != 0,
            excluded_reason: row.get("excluded_reason")?,
            url: row.get("url")?,
            captured_at: row.get("captured_at")?,
        })
    }

    pub fn get_listings_for_snapshot(
        &self,
        community_id: i64,
        snapshot_date: Option<&str>,
        listing_type: Option<&str>,
        include_excluded: bool,
    ) -> Result<Vec<ListingRecord>> {
        let conn = self.connect()?;
        let target_date: String = match snapshot_date {
            Some(d) if !d.trim().is_empty() => d.to_string(),
            _ => {
                let latest: Option<String> = conn
                    .query_row(
                        "SELECT snapshot_date FROM daily_snapshots WHERE community_id = ?1 ORDER BY snapshot_date DESC LIMIT 1",
                        params![community_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                match latest {
                    Some(d) => d,
                    None => return Ok(Vec::new()),
                }
            }
        };

        let mut sql = String::from(
            "SELECT * FROM listing_records WHERE community_id = ?1 AND snapshot_date = ?2",
        );
        let filter_type = match listing_type {
            Some(lt @ ("sale" | "rent")) => Some(lt),
            _ => None,
        };
        if filter_type.is_some() {
            sql.push_str(" AND listing_type = ?3");
        }
        if !include_excluded {
            sql.push_str(" AND (excluded_reason = '' OR excluded_reason IS NULL)");
        }
        sql.push_str(" ORDER BY is_outlier ASC, area_sqm ASC");

        let mut stmt = conn.prepare(&sql)?;
        let mut out = Vec::new();
        if let Some(lt) = filter_type {
            let rows = stmt.query_map(params![community_id, target_date, lt], Self::row_to_listing)?;
            for r in rows {
                out.push(r?);
            }
        } else {
            let rows = stmt.query_map(params![community_id, target_date], Self::row_to_listing)?;
            for r in rows {
                out.push(r?);
            }
        }
        Ok(out)
    }

    pub fn get_recent_listings_for_community(
        &self,
        community_id: i64,
        max_dates: i64,
    ) -> Result<Vec<ListingRecord>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            r#"
            SELECT * FROM listing_records
            WHERE community_id = ?1
              AND (excluded_reason = '' OR excluded_reason IS NULL)
              AND snapshot_date IN (
                  SELECT DISTINCT snapshot_date FROM daily_snapshots
                  WHERE community_id = ?1
                  ORDER BY snapshot_date DESC
                  LIMIT ?2
              )
            ORDER BY snapshot_date ASC, id ASC
            "#,
        )?;
        let rows = stmt.query_map(params![community_id, max_dates.clamp(1, 90)], Self::row_to_listing)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_recent_listings_all_communities(
        &self,
        max_dates: i64,
    ) -> Result<std::collections::HashMap<i64, Vec<ListingRecord>>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            r#"
            WITH recent_dates AS (
                SELECT community_id, snapshot_date,
                       ROW_NUMBER() OVER (PARTITION BY community_id ORDER BY snapshot_date DESC) AS rn
                FROM (SELECT DISTINCT community_id, snapshot_date FROM daily_snapshots)
            )
            SELECT l.*
            FROM listing_records l
            INNER JOIN recent_dates r
                ON l.community_id = r.community_id AND l.snapshot_date = r.snapshot_date
            WHERE r.rn <= ?1
              AND (l.excluded_reason = '' OR l.excluded_reason IS NULL)
            ORDER BY l.community_id ASC, l.snapshot_date ASC, l.id ASC
            "#,
        )?;
        let rows = stmt.query_map(params![max_dates.clamp(1, 90)], Self::row_to_listing)?;
        let mut grouped: std::collections::HashMap<i64, Vec<ListingRecord>> =
            std::collections::HashMap::new();
        for r in rows {
            let rec = r?;
            if let Some(cid) = rec.community_id {
                grouped.entry(cid).or_default().push(rec);
            }
        }
        Ok(grouped)
    }

    pub fn start_sync_run(&self, trigger_type: &str, total_communities: usize) -> Result<i64> {
        let conn = self.connect()?;
        let started_at = now_iso();
        let meta = json!({
            "pid": std::process::id(),
            "heartbeat_at": started_at,
        });
        conn.execute(
            "INSERT INTO sync_runs (started_at, trigger_type, total_communities, status, summary_json) VALUES (?1, ?2, ?3, 'running', ?4)",
            params![
                started_at,
                trigger_type,
                total_communities as i64,
                serde_json::to_string(&meta)?
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn update_sync_run_progress(
        &self,
        run_id: i64,
        succeeded: usize,
        failed: usize,
    ) -> Result<()> {
        let conn = self.connect()?;
        let meta = json!({
            "pid": std::process::id(),
            "heartbeat_at": now_iso(),
        });
        conn.execute(
            "UPDATE sync_runs SET succeeded = ?1, failed = ?2, summary_json = ?3 WHERE id = ?4 AND status = 'running'",
            params![
                succeeded as i64,
                failed as i64,
                serde_json::to_string(&meta)?,
                run_id
            ],
        )?;
        Ok(())
    }

    pub fn recover_interrupted_sync_runs(
        &self,
        policy: SyncRecoveryPolicy,
        stale_minutes: i64,
    ) -> Result<Vec<i64>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, trigger_type, started_at, summary_json FROM sync_runs WHERE status = 'running' ORDER BY id ASC",
        )?;
        let candidates: Vec<(i64, String, String, Option<String>)> = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })?
            .filter_map(|r| r.ok())
            .collect();
        drop(stmt);

        if candidates.is_empty() {
            return Ok(Vec::new());
        }

        let now_dt = Local::now().naive_local();
        let threshold_secs = stale_minutes.max(1) * 60;
        let mut stale_ids: Vec<i64> = Vec::new();

        for (id, trigger_type, started_at, summary_raw) in candidates {
            let is_interactive = matches!(
                trigger_type.as_str(),
                "desktop" | "desktop_startup" | "web" | "web_startup"
            );
            let mut is_stale =
                policy == SyncRecoveryPolicy::InterruptInteractiveAndStale && is_interactive;
            if !is_stale {
                let hb = summary_raw
                    .as_deref()
                    .and_then(|s| serde_json::from_str::<Value>(s).ok())
                    .and_then(|v| {
                        v.get("heartbeat_at")
                            .and_then(|x| x.as_str())
                            .map(|s| s.to_string())
                    });
                let ts_str = hb.as_deref().unwrap_or(started_at.as_str());
                let parsed = NaiveDateTime::parse_from_str(ts_str, "%Y-%m-%d %H:%M:%S")
                    .or_else(|_| NaiveDateTime::parse_from_str(ts_str, "%Y-%m-%dT%H:%M:%S"));
                match parsed {
                    Ok(dt) => {
                        let age_secs = now_dt.signed_duration_since(dt).num_seconds();
                        if age_secs >= threshold_secs {
                            is_stale = true;
                        }
                    }
                    Err(_) => {
                        is_stale = true;
                    }
                }
            }
            if is_stale {
                stale_ids.push(id);
            }
        }

        if stale_ids.is_empty() {
            return Ok(stale_ids);
        }

        let recovered_at = now_iso();
        for id in &stale_ids {
            conn.execute(
                "UPDATE sync_runs SET status = 'interrupted', finished_at = COALESCE(finished_at, ?1) WHERE id = ?2 AND status = 'running'",
                params![recovered_at, id],
            )?;
        }
        Ok(stale_ids)
    }

    pub fn finish_sync_run(
        &self,
        run_id: i64,
        succeeded: usize,
        failed: usize,
        status: &str,
        summary: &Value,
    ) -> Result<()> {
        let conn = self.connect()?;
        conn.execute(
            "UPDATE sync_runs SET finished_at = ?1, succeeded = ?2, failed = ?3, status = ?4, summary_json = ?5 WHERE id = ?6",
            params![
                now_iso(),
                succeeded as i64,
                failed as i64,
                status,
                serde_json::to_string(summary)?,
                run_id,
            ],
        )?;
        Ok(())
    }

    pub fn list_sync_runs(&self, limit: i64) -> Result<Vec<SyncRunRecord>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare("SELECT * FROM sync_runs ORDER BY id DESC LIMIT ?1")?;
        let rows = stmt.query_map(params![limit], Self::row_to_sync_run)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    fn row_to_sync_run(row: &rusqlite::Row<'_>) -> rusqlite::Result<SyncRunRecord> {
        let s_json: Option<String> = row.get("summary_json")?;
        let summary = s_json
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_else(|| json!({}));
        Ok(SyncRunRecord {
            id: row.get("id")?,
            started_at: row.get("started_at")?,
            finished_at: row.get("finished_at")?,
            trigger_type: row.get("trigger_type")?,
            total_communities: row.get("total_communities")?,
            succeeded: row.get("succeeded")?,
            failed: row.get("failed")?,
            status: row.get("status")?,
            summary,
        })
    }

    pub fn get_latest_sync_run(&self) -> Result<Option<SyncRunRecord>> {
        Ok(self.list_sync_runs(1)?.into_iter().next())
    }

    pub fn get_active_external_sync_run(
        &self,
        ignore_pid: Option<u32>,
        max_heartbeat_age_secs: i64,
    ) -> Result<Option<SyncRunRecord>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT * FROM sync_runs WHERE status = 'running' ORDER BY id DESC LIMIT 4",
        )?;
        let rows = stmt.query_map([], Self::row_to_sync_run)?;
        let now_dt = Local::now().naive_local();
        let max_age = max_heartbeat_age_secs.max(30);
        for row in rows {
            let run = row?;
            if let Some(my_pid) = ignore_pid {
                if run.summary.get("pid").and_then(Value::as_u64) == Some(u64::from(my_pid)) {
                    continue;
                }
            }
            let ts_str = run
                .summary
                .get("heartbeat_at")
                .and_then(Value::as_str)
                .unwrap_or(run.started_at.as_str());
            let parsed = NaiveDateTime::parse_from_str(ts_str, "%Y-%m-%d %H:%M:%S")
                .or_else(|_| NaiveDateTime::parse_from_str(ts_str, "%Y-%m-%dT%H:%M:%S"));
            if let Ok(dt) = parsed {
                let age_secs = now_dt.signed_duration_since(dt).num_seconds();
                if (-300..=max_age).contains(&age_secs) {
                    return Ok(Some(run));
                }
            }
        }
        Ok(None)
    }

    pub fn upsert_market_price_history(
        &self,
        city_code: &str,
        city: &str,
        scope_name: &str,
        points: &[(String, f64, Option<i64>)],
        source_label: &str,
    ) -> Result<usize> {
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;
        let now = now_iso();
        let mut count = 0usize;
        {
            let mut stmt = tx.prepare(
                r#"
                INSERT INTO market_price_history (
                    city_code, city, scope_name, month_ym, avg_price_sqm,
                    deal_count, source, source_label, fetched_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'fang_fangjia', ?7, ?8)
                ON CONFLICT(city_code, scope_name, month_ym) DO UPDATE SET
                    city = excluded.city,
                    avg_price_sqm = excluded.avg_price_sqm,
                    deal_count = excluded.deal_count,
                    source_label = excluded.source_label,
                    fetched_at = excluded.fetched_at
                "#,
            )?;
            for (ym, price, deals) in points {
                if *price <= 0.0 || ym.is_empty() {
                    continue;
                }
                stmt.execute(params![
                    city_code,
                    city,
                    scope_name,
                    ym,
                    price,
                    deals,
                    source_label,
                    now
                ])?;
                count += 1;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    pub fn has_market_history_today(&self, city_code: &str, today: &str) -> Result<bool> {
        let conn = self.connect()?;
        let prefix = format!("{today}%");
        let cnt: i64 = conn.query_row(
            "SELECT COUNT(*) FROM market_price_history WHERE city_code = ?1 AND fetched_at LIKE ?2",
            params![city_code, prefix],
            |r| r.get(0),
        )?;
        Ok(cnt > 0)
    }

    pub fn get_market_price_history(
        &self,
        city_code: Option<&str>,
        months: usize,
    ) -> Result<Vec<Value>> {
        let conn = self.connect()?;
        let mut stmt = if city_code.is_some() {
            conn.prepare(
                "SELECT city_code, city, scope_name, month_ym, avg_price_sqm, deal_count, source_label, fetched_at
                 FROM market_price_history
                 WHERE city_code = ?1
                 ORDER BY scope_name ASC, month_ym ASC",
            )?
        } else {
            conn.prepare(
                "SELECT city_code, city, scope_name, month_ym, avg_price_sqm, deal_count, source_label, fetched_at
                 FROM market_price_history
                 ORDER BY city_code ASC, scope_name ASC, month_ym ASC",
            )?
        };

        type HistRow = (String, String, String, String, f64, Option<i64>, String, String);
        let mut grouped: std::collections::BTreeMap<(String, String), Vec<HistRow>> =
            std::collections::BTreeMap::new();

        let mapper = |row: &rusqlite::Row<'_>| -> rusqlite::Result<HistRow> {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
            ))
        };

        if let Some(cc) = city_code {
            let rows = stmt.query_map(params![cc], mapper)?;
            for r in rows {
                let row = r?;
                grouped
                    .entry((row.0.clone(), row.2.clone()))
                    .or_default()
                    .push(row);
            }
        } else {
            let rows = stmt.query_map([], mapper)?;
            for r in rows {
                let row = r?;
                grouped
                    .entry((row.0.clone(), row.2.clone()))
                    .or_default()
                    .push(row);
            }
        }

        let mut out = Vec::new();
        for ((cc, scope), mut pts) in grouped {
            if pts.len() > months && months > 0 {
                let skip = pts.len() - months;
                pts.drain(0..skip);
            }
            if pts.is_empty() {
                continue;
            }
            let city = pts[0].1.clone();
            let source_label = pts.last().map(|p| p.6.clone()).unwrap_or_default();
            let fetched_at = pts.last().map(|p| p.7.clone()).unwrap_or_default();
            let first_price = pts.first().map(|p| p.4).unwrap_or(0.0);
            let latest_price = pts.last().map(|p| p.4).unwrap_or(0.0);
            let change_pct = if first_price > 0.0 {
                Some(((latest_price - first_price) / first_price * 10000.0).round() / 100.0)
            } else {
                None
            };
            let point_vals: Vec<Value> = pts
                .iter()
                .map(|p| {
                    json!({
                        "month": p.3,
                        "price": p.4,
                        "deals": p.5,
                    })
                })
                .collect();
            out.push(json!({
                "city_code": cc,
                "city": city,
                "scope_name": scope,
                "source_label": source_label,
                "fetched_at": fetched_at,
                "first_price": first_price,
                "latest_price": latest_price,
                "change_pct": change_pct,
                "points": point_vals,
            }));
        }
        Ok(out)
    }

    pub(crate) fn snapshot_source_metas_at(&self, fetched_at: &str) -> Result<Vec<Value>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare("SELECT source_meta_json FROM daily_snapshots WHERE fetched_at = ?1")?;
        let rows = stmt.query_map([fetched_at], |r| r.get::<_, String>(0))?;
        let mut metas = Vec::new();
        for row in rows {
            if let Ok(meta) = serde_json::from_str::<Value>(&row?) {
                metas.push(meta);
            }
        }
        Ok(metas)
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let conn = self.connect()?;
        conn.query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, value, now_iso()],
        )?;
        Ok(())
    }

    pub fn save_market_briefing(&self, rec: &BriefingInsert<'_>) -> Result<i64> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO market_briefings (
                briefing_date, created_at, trigger_type, headline, alert_count, summary_json, delivery_status
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                rec.briefing_date,
                rec.created_at,
                rec.trigger_type,
                rec.headline,
                rec.alert_count as i64,
                serde_json::to_string(rec.summary)?,
                serde_json::to_string(rec.delivery)?,
            ],
        )?;
        let id = conn.last_insert_rowid();
        let _ = conn.execute(
            "DELETE FROM market_briefings WHERE id NOT IN (SELECT id FROM market_briefings ORDER BY id DESC LIMIT 30)",
            [],
        );
        Ok(id)
    }

    pub fn list_market_briefings(&self, limit: usize) -> Result<Vec<Value>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id, briefing_date, created_at, trigger_type, headline, alert_count, summary_json, delivery_status
             FROM market_briefings
             ORDER BY id DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit.clamp(1, 50) as i64], |row| {
            let summary_raw: String = row.get(6)?;
            let delivery_raw: String = row.get(7)?;
            Ok(json!({
                "id": row.get::<_, i64>(0)?,
                "briefing_date": row.get::<_, String>(1)?,
                "created_at": row.get::<_, String>(2)?,
                "trigger_type": row.get::<_, String>(3)?,
                "headline": row.get::<_, String>(4)?,
                "alert_count": row.get::<_, i64>(5)?,
                "briefing": serde_json::from_str::<Value>(&summary_raw).unwrap_or_else(|_| json!({})),
                "delivery": serde_json::from_str::<Value>(&delivery_raw).unwrap_or_else(|_| json!({})),
            }))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn update_community_geo(
        &self,
        community_id: i64,
        latitude: Option<f64>,
        longitude: Option<f64>,
        geo_source: &str,
        geo_address: &str,
        geo_bizcircle: &str,
    ) -> Result<Option<Community>> {
        let now = now_iso();
        let conn = self.connect()?;
        let affected = conn.execute(
            r#"
            UPDATE communities SET
                latitude = COALESCE(?1, latitude),
                longitude = COALESCE(?2, longitude),
                geo_source = CASE WHEN ?3 != '' THEN ?3 ELSE geo_source END,
                geo_address = CASE WHEN ?4 != '' THEN ?4 ELSE geo_address END,
                geo_bizcircle = CASE WHEN ?5 != '' THEN ?5 ELSE geo_bizcircle END,
                geo_updated_at = ?6,
                updated_at = ?6
            WHERE id = ?7
            "#,
            params![
                latitude,
                longitude,
                geo_source.trim(),
                geo_address.trim(),
                geo_bizcircle.trim(),
                now,
                community_id,
            ],
        )?;
        if affected == 0 {
            return Ok(None);
        }
        self.get_community(community_id)
    }

    pub fn get_city_boundary(&self, cache_key: &str) -> Result<Option<Value>> {
        let conn = self.connect()?;
        conn.query_row(
            "SELECT cache_key, city, province, adcode, level, center_lng, center_lat, bbox_json, geojson, fetched_at
             FROM city_boundaries WHERE cache_key = ?1",
            params![cache_key],
            |row| {
                let bbox_raw: String = row.get(7)?;
                let gj_raw: String = row.get(8)?;
                let center_lng: Option<f64> = row.get(5)?;
                let center_lat: Option<f64> = row.get(6)?;
                Ok(json!({
                    "cache_key": row.get::<_, String>(0)?,
                    "city": row.get::<_, String>(1)?,
                    "province": row.get::<_, String>(2)?,
                    "adcode": row.get::<_, String>(3)?,
                    "level": row.get::<_, String>(4)?,
                    "center": match (center_lng, center_lat) {
                        (Some(x), Some(y)) => json!([x, y]),
                        _ => Value::Null,
                    },
                    "bbox": serde_json::from_str::<Value>(&bbox_raw).unwrap_or_else(|_| json!([])),
                    "geojson": serde_json::from_str::<Value>(&gj_raw).unwrap_or_else(|_| json!({})),
                    "fetched_at": row.get::<_, String>(9)?,
                }))
            },
        )
        .optional()
        .map_err(Into::into)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_city_boundary(
        &self,
        cache_key: &str,
        city: &str,
        province: &str,
        adcode: &str,
        level: &str,
        center: Option<(f64, f64)>,
        bbox: &[f64],
        geojson: &Value,
    ) -> Result<()> {
        let conn = self.connect()?;
        let now = now_iso();
        conn.execute(
            r#"
            INSERT INTO city_boundaries (
                cache_key, city, province, adcode, level, center_lng, center_lat, bbox_json, geojson, fetched_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            ON CONFLICT(cache_key) DO UPDATE SET
                city = excluded.city,
                province = excluded.province,
                adcode = excluded.adcode,
                level = excluded.level,
                center_lng = excluded.center_lng,
                center_lat = excluded.center_lat,
                bbox_json = excluded.bbox_json,
                geojson = excluded.geojson,
                fetched_at = excluded.fetched_at
            "#,
            params![
                cache_key,
                city,
                province,
                adcode,
                level,
                center.map(|c| c.0),
                center.map(|c| c.1),
                serde_json::to_string(bbox)?,
                serde_json::to_string(geojson)?,
                now,
            ],
        )?;
        Ok(())
    }
}
