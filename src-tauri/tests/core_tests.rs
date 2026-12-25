use home_viewer_lib::analytics::{
    compute_daily_snapshot, compute_deltas, compute_net_yield, compute_source_breakdown,
    filter_and_flag_listings, matches_community, SnapshotContext,
};
use home_viewer_lib::anjuke::{parse_anjuke_community_page, parse_anjuke_rent_page};
use home_viewer_lib::cities::{count_cities_for_source, list_cities, resolve_city};
use home_viewer_lib::config::AppPaths;
use home_viewer_lib::db::Database;
use home_viewer_lib::fang::{
    encode_gbk_url, parse_fang_esf_page, parse_fang_weekreport, parse_fang_xiaoqu_detail,
    parse_fang_xiaoqu_search, parse_fang_zf_mobile_detail_area, parse_fang_zu_pc_page,
};
use home_viewer_lib::fc917::{parse_917_chuzu_page, parse_917_sell_page, parse_917_xiaoqu_page};
use home_viewer_lib::five_i_five_j::{
    parse_5i5j_esf_page, parse_5i5j_xiaoqu_page, parse_5i5j_zu_page,
};
use home_viewer_lib::models::{Community, DailySnapshot, ListingRecord};
use home_viewer_lib::presets::install_fuzhou_core_preset;
use home_viewer_lib::service::HomeViewerService;
use home_viewer_lib::sources::SourceConfig;
use std::path::PathBuf;
use tempfile::tempdir;

fn make_comm() -> Community {
    Community {
        id: Some(1),
        display_name: "中海寰宇公寓".into(),
        province: "福建".into(),
        city: "福州".into(),
        city_code: "fz".into(),
        district: "高新区".into(),
        search_keyword: "中海寰宇".into(),
        fang_newcode: "2212151916".into(),
        source_preference: String::new(),
        match_keywords: vec!["中海寰宇天下".into()],
        exclude_keywords: vec![],
        property_segment: "apartment".into(),
        min_area: Some(15.0),
        max_area: Some(65.0),
        room_counts: vec![],
        title_include_keywords: vec![],
        title_exclude_keywords: vec![],
        dedup_similar: true,
        sale_discount_pct: 8.0,
        vacancy_months: 1.0,
        annual_holding_cost_sqm: 24.0,
        tx_cost_pct: 6.0,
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
    }
}

fn make_sale(id: &str, label: &str, title: &str, area: f64, total_wan: f64, unit: f64, rooms: &str) -> ListingRecord {
    ListingRecord {
        id: None,
        snapshot_id: None,
        community_id: None,
        snapshot_date: None,
        listing_type: "sale".into(),
        source: "fang_esf".into(),
        source_listing_id: id.into(),
        title: title.into(),
        community_label: label.into(),
        area_sqm: Some(area),
        total_price_wan: Some(total_wan),
        unit_price_sqm: Some(unit),
        monthly_rent: None,
        rent_per_sqm_month: None,
        rooms: rooms.into(),
        orientation: String::new(),
        rent_mode: String::new(),
        is_outlier: false,
        excluded_reason: String::new(),
        url: String::new(),
        captured_at: String::new(),
    }
}

fn make_rent(id: &str, label: &str, title: &str, area: f64, rent: f64, rooms: &str) -> ListingRecord {
    ListingRecord {
        id: None,
        snapshot_id: None,
        community_id: None,
        snapshot_date: None,
        listing_type: "rent".into(),
        source: "fang_zu".into(),
        source_listing_id: id.into(),
        title: title.into(),
        community_label: label.into(),
        area_sqm: Some(area),
        total_price_wan: None,
        unit_price_sqm: None,
        monthly_rent: Some(rent),
        rent_per_sqm_month: Some((rent / area * 100.0).round() / 100.0),
        rooms: rooms.into(),
        orientation: String::new(),
        rent_mode: "整租".into(),
        is_outlier: false,
        excluded_reason: String::new(),
        url: String::new(),
        captured_at: String::new(),
    }
}

#[test]
fn test_city_resolution_variants() {
    for q in ["福州", "福州市", "福建省福州市", "fz", "福州市高新区"] {
        let c = resolve_city(q).expect("should resolve fuzhou");
        assert_eq!(c.name, "福州");
        assert_eq!(c.fang_code, "fz");
    }
    let bj = resolve_city("北京市").unwrap();
    assert_eq!(bj.fang_code, "bj");
    assert!(!list_cities("", 20).is_empty());
}

#[test]
fn test_matches_community_and_analytics_dedup_iqr_net() {
    let comm = make_comm();
    let ok = make_sale("1", "中海寰宇天下", "精装复式", 43.0, 43.0, 10000.0, "2室1厅");
    let neighbor = make_sale("2", "群升江山城", "紧邻中海寰宇天下", 43.0, 43.0, 10000.0, "2室1厅");
    let near_ad = make_sale("3", "", "中海寰宇天下附近好房", 43.0, 43.0, 10000.0, "2室1厅");
    assert!(matches_community(&ok, &comm));
    assert!(!matches_community(&neighbor, &comm));
    assert!(!matches_community(&near_ad, &comm));

    let sales = vec![
        make_sale("s1", "中海寰宇天下", "房东直卖好房", 43.0, 43.0, 10000.0, "1室1厅"),
        make_sale("s2", "中海寰宇天下", "经纪人重复铺房", 43.0, 43.0, 10000.0, "1室1厅"),
        make_sale("s3", "中海寰宇天下", "朝南单身公寓", 44.0, 44.0, 10000.0, "1室1厅"),
        make_sale("s4", "中海寰宇天下", "精装拎包入住", 45.0, 46.0, 10222.0, "1室1厅"),
        make_sale("s5", "中海寰宇天下", "高楼层采光好", 46.0, 46.5, 10108.0, "1室1厅"),
        make_sale("s6", "中海寰宇天下", "近地铁口公寓", 42.0, 41.5, 9880.0, "1室1厅"),
        make_sale("s7", "中海寰宇天下", "急售性价比高", 43.5, 43.5, 10000.0, "1室1厅"),
        make_sale("s8", "中海寰宇天下", "乱报价异常房源", 43.0, 150.0, 34883.0, "1室1厅"),
    ];
    let rents = vec![
        make_rent("r1", "中海寰宇天下", "整租1室精装", 43.0, 1500.0, "1室1厅"),
        make_rent("r2", "中海寰宇天下", "整租1室朝南", 45.0, 1575.0, "1室1厅"),
    ];
    let (snap, stored) = compute_daily_snapshot(
        &comm,
        "2026-12-07",
        "2026-12-07 10:00:00",
        sales,
        rents,
        SnapshotContext::default(),
    );
    assert_eq!(snap.status, "ok");
    assert_eq!(snap.sale_count_deduped, 1);
    assert_eq!(snap.sale_count_valid, 6);
    assert!(stored.iter().any(|r| r.source_listing_id == "s8" && r.is_outlier));
    assert!(snap.annual_yield_pct.unwrap() > 4.0);
    assert!(snap.net_annual_yield_pct.unwrap() < snap.annual_yield_pct.unwrap());

    let net = compute_net_yield(Some(10000.0), Some(50.0), 0.0, 0.0, 0.0, 0.0);
    assert_eq!(net.net_annual_yield_pct, Some(6.0));
    assert_eq!(net.effective_sale_unit, Some(10000.0));

    let mut room_comm = make_comm();
    room_comm.room_counts = vec![2];
    let mixed = vec![
        make_rent("m1", "中海寰宇天下", "一室单层", 43.0, 1400.0, "1室1厅"),
        make_rent("m2", "中海寰宇天下", "复式LOFT两房", 45.0, 2200.0, "2室1厅"),
    ];
    let (_, clean_r, _) = filter_and_flag_listings(mixed, &room_comm, "rent");
    assert_eq!(clean_r.len(), 1);
    assert_eq!(clean_r[0].source_listing_id, "m2");

    let mut prev = DailySnapshot::new_empty(1, "2026-12-06".into(), "2026-12-06 09:30:00".into());
    prev.annual_yield_pct = Some(4.0);
    prev.net_annual_yield_pct = Some(3.6);
    prev.sale_unit_median = Some(10000.0);
    prev.rent_unit_median = Some(33.33);
    prev.payback_years = Some(25.0);
    let deltas = compute_deltas(Some(&snap), Some(&prev));
    assert!(deltas.get("yield_bps").and_then(|v| v.as_f64()).is_some());
}

#[test]
fn test_fang_parsers_and_gbk_encoding() {
    assert!(!encode_gbk_url("中海寰宇").is_empty());

    let esf_html = r#"
    <input data-id="total" value="1" />
    <ul id="content">
      <li class="listhouse">
        <a href="/esf/fz/123_456.html">
          <div class="txt">
            <h3>中海寰宇精装复式</h3>
            <p><span>2室1厅</span><span>43.5㎡</span><span>南</span><span>中海寰宇天下</span></p>
            <div class="price"><em>45万</em><span class="del-price">10345元/㎡</span></div>
          </div>
        </a>
      </li>
    </ul>
    <ul id="content">
      <li class="listhouse">
        <a href="/esf/fz/999_888.html">
          <div class="txt">
            <h3>附近推荐楼盘不应混入</h3>
            <p><span>3室2厅</span><span>110㎡</span><span>其他小区</span></p>
            <div class="price"><em>200万</em><span class="del-price">18181元/㎡</span></div>
          </div>
        </a>
      </li>
    </ul>
    "#;
    let (esf_items, total) = parse_fang_esf_page(esf_html);
    assert_eq!(total, 1);
    assert_eq!(esf_items.len(), 1);
    assert_eq!(esf_items[0].community_label, "中海寰宇天下");
    assert_eq!(esf_items[0].area_sqm, Some(43.5));

    let zu_html = r#"
    <span>共2页</span>
    <dl class="list">
      <dd class="info">
        <p class="title"><a href="/chuzu/3_100200_1.htm" title="整租中海寰宇复式">整租中海寰宇复式</a></p>
        <p class="font15">整租<span>|</span>2室1厅<span>|</span>45㎡<span>|</span>朝南</p>
        <p class="gray6"><a>高新区</a><a>中海寰宇天下</a></p>
        <span class="price">2200</span>
      </dd>
    </dl>
    "#;
    let (zu_items, pages) = parse_fang_zu_pc_page(zu_html);
    assert_eq!(pages, 2);
    assert_eq!(zu_items.len(), 1);
    assert_eq!(zu_items[0].monthly_rent, Some(2200.0));
    assert_eq!(zu_items[0].area_sqm, Some(45.0));

    let xq_html = r#"
    <ul id="houselist">
      <li data-bg='{"newcode":"2212151916"}'>
        <a href="/xiaoqu/fz/2212151916.html"><h3>中海寰宇天下</h3></a>
        <p class="x-intro"><span>高新区-南屿</span></p>
        <div class="price"><em>17110元/㎡</em><span class="jt-dn">0.12%</span></div>
      </li>
      <li><a href="/download.html"><h3>下载房天下APP</h3></a></li>
    </ul>
    "#;
    let xq = parse_fang_xiaoqu_search(xq_html);
    assert_eq!(xq.len(), 1);
    assert_eq!(xq[0]["newcode"], "2212151916");

    let detail_html = "<h1>中海寰宇天下</h1><div><span class=\"up\">10.1%</span> 17110 元/㎡ 比上月 <span class=\"down\">0.1%</span> 小区参考价 建筑年代 2019 房屋总数 5000户</div>";
    let bm = parse_fang_xiaoqu_detail(detail_html, "2212151916", "https://m.fang.com/xiaoqu/fz/2212151916.html");
    assert_eq!(bm.benchmark_price_sqm, Some(17110.0));
    assert_eq!(bm.benchmark_mom_pct, Some(-0.1));
    let bm2 = parse_fang_weekreport("<div>较高 交易热度 本小区均价环比上周下降 0.35%</div>", bm);
    assert_eq!(bm2.heat_level, "较高");
    assert_eq!(bm2.weekly_wow_pct, Some(-0.35));

    let mob_area = parse_fang_zf_mobile_detail_area("<div>43.5㎡ 面积 朝南</div>");
    assert_eq!(mob_area, Some(43.5));
}

#[test]
fn test_temp_db_preset_idempotency_and_csv_export() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("test.db");
    let paths = AppPaths {
        root_dir: dir.path().to_path_buf(),
        data_dir: dir.path().to_path_buf(),
        db_path: db_path.clone(),
        log_dir: dir.path().join("logs"),
        frontend_dir: dir.path().join("frontend"),
        exe_path: dir.path().join("home-viewer.exe"),
    };
    let db = Database::open(&db_path).unwrap();
    let svc = HomeViewerService::from_db(db, paths);

    let r1 = install_fuzhou_core_preset(&svc).unwrap();
    assert_eq!(r1["total_watchlist"].as_u64(), Some(52));
    let r2 = install_fuzhou_core_preset(&svc).unwrap();
    assert_eq!(r2["added_count"].as_u64(), Some(0));
    assert_eq!(r2["total_watchlist"].as_u64(), Some(52));

    let ov = svc.get_overview(30).unwrap();
    assert_eq!(ov["district_summary"].as_array().unwrap().len(), 5);

    let csv_out = svc.export_data("csv", None, 30).unwrap();
    assert!(csv_out.starts_with('\u{feff}'));
    assert!(!csv_out.contains("\r\n"));
}

#[test]
fn test_existing_live_database_reads_cleanly_without_mutation() {
    let live_db = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("data")
        .join("home_viewer.db");
    if !live_db.exists() {
        return;
    }
    let db = Database::open(&live_db).expect("Rust SQLite layer must read existing Python-created DB cleanly");
    let comms = db.list_communities(false).unwrap();
    assert!(comms.len() >= 52, "All 52 baseline Fuzhou communities must be preserved intact (found {})", comms.len());

    let paths = AppPaths::resolve();
    let svc = HomeViewerService::from_db(db, paths);
    let ov = svc.get_overview(30).unwrap();
    assert_eq!(ov["total_communities"].as_u64(), Some(comms.len() as u64));
    assert!(ov["district_summary"].as_array().unwrap().len() >= 5);

    let first_id = comms[0].id.unwrap();
    let hist = svc.db.get_snapshots_history(first_id, 30).unwrap();
    assert!(!hist.is_empty());
    let listings = svc.db.get_listings_for_snapshot(first_id, None, None, true).unwrap();
    assert!(!listings.is_empty());
}

#[test]
fn test_multi_source_parsers_and_recommendation_isolation() {
    let html_917_sell = r#"
    <div class="hList">
      <div class="list rel" id="sellHouseList">
        <div class="info rel">
          <p class="title"><a href="/sell/07835912808595.html" title="中海寰宇天下 2室1厅 55.00万">中海寰宇天下 2室1厅 55.00万</a></p>
          <p>2室1厅1卫 <span class="line">|</span> 40.29m² <span class="line">|</span> 北朝向 <span class="line">|</span> 住宅</p>
          <p class="hlistP"><a href="/sell/x2315232/" title="中海寰宇天下"><span>中海寰宇天下</span></a></p>
          <div class="moreInfo"><p><span class="price">55万元</span></p><p class="danjia">13651元/m²</p></div>
        </div>
      </div>
    </div>
    <div>猜你喜欢</div>
    <div class="list rel">
      <div class="info rel">
        <p class="title"><a href="/sell/999999.html" title="推荐其他小区">推荐其他小区</a></p>
        <p>3室2厅 <span class="line">|</span> 110m²</p>
        <p class="hlistP"><a href="/sell/x999/" title="不应混入小区">不应混入小区</a></p>
        <div class="moreInfo"><span class="price">200万元</span><p class="danjia">18181元/m²</p></div>
      </div>
    </div>
    "#;
    let (s917, _) = parse_917_sell_page(html_917_sell, "fz.917fc.com");
    assert_eq!(s917.len(), 1);
    assert_eq!(s917[0].source, "917fc_esf");
    assert_eq!(s917[0].community_label, "中海寰宇天下");
    assert_eq!(s917[0].area_sqm, Some(40.29));
    assert_eq!(s917[0].total_price_wan, Some(55.0));
    assert_eq!(s917[0].unit_price_sqm, Some(13651.0));

    let html_917_zu = r#"
    <div class="hList">
      <div class="list rel">
        <div class="info rel">
          <p class="title"><a href="/chuzu/956a1d6872847.html" title="中海寰宇天下 1室1厅">中海寰宇天下 1室1厅</a></p>
          <p>1室1厅1卫 <span class="line">|</span> 南北朝向 <span class="line">|</span> 43m² <span class="line">|</span> 住宅</p>
          <p class="hlistP"><a href="/chuzu/x2315232/" title="中海寰宇天下"><span>中海寰宇天下</span></a></p>
          <div class="moreInfo"><p><span class="price">1300</span><span>元/月</span></p></div>
        </div>
      </div>
    </div>
    "#;
    let (r917, _) = parse_917_chuzu_page(html_917_zu, "fz.917fc.com");
    assert_eq!(r917.len(), 1);
    assert_eq!(r917[0].source, "917fc_zu");
    assert_eq!(r917[0].monthly_rent, Some(1300.0));
    assert_eq!(r917[0].area_sqm, Some(43.0));
    assert_eq!(r917[0].rent_mode, "整租");

    let html_917_xq = r#"
    <div class="hList">
      <div class="list rel">
        <div class="xqInfoLeft">
          <div class="title title1"><a href="/xiaoqu/088a382315232.html" title="中海寰宇天下">中海寰宇天下</a></div>
          <div class="title"><p>在售<span><a href="/sell/x2315232/">7</a></span>套</p><p>在租<span><a href="/chuzu/x2315232/">16</a></span>套</p></div>
          <div class="title aHover"><p><a href="/xiaoqu/o2q350121/">闽侯</a> - <a href="/xiaoqu/o2q35012103/">乌龙江大道</a></p><p>2016年建造</p></div>
        </div>
        <div class="xqInfoRight"><p class="danjia">25331 元/m²</p><p class="sellhb">环比上月 +1.28%</p></div>
      </div>
    </div>
    "#;
    let x917 = parse_917_xiaoqu_page(html_917_xq, "fz.917fc.com");
    assert_eq!(x917.len(), 1);
    assert_eq!(x917[0]["benchmark_price_sqm"], 25331.0);
    assert_eq!(x917[0]["benchmark_mom_pct"], 1.28);

    let html_5i5j_esf = r#"
    <div>望京西园二手房共找到226套房源</div>
    <ul class="er_list">
      <li>
        <a data-href="https://m.5i5j.com/bj/ershoufang/505070747.html">
          <div class="img_con">
            <h3>望京西园三区·3室·2厅 边户全明</h3>
            <p class="huxing">3室2厅2卫 <span>|</span>133.21㎡ <span>|</span>南北 <span>|</span>望京西园三区</p>
            <div class="price"><span class="price_zong"><i class="i_big">550</i><i class="i_wan">万</i></span><span class="dan_jia">41288元/㎡</span></div>
          </div>
        </a>
      </li>
    </ul>
    "#;
    let (s5, tot5) = parse_5i5j_esf_page(html_5i5j_esf);
    assert_eq!(tot5, 226);
    assert_eq!(s5.len(), 1);
    assert_eq!(s5[0].source, "5i5j_esf");
    assert_eq!(s5[0].community_label, "望京西园三区");
    assert_eq!(s5[0].area_sqm, Some(133.21));
    assert_eq!(s5[0].total_price_wan, Some(550.0));

    let (empty5, _) = parse_5i5j_esf_page("<div>没有找到符合条件的房源 共找到0套房源 为你推荐二手房<ul class='er_list'><li><a data-href='https://m.5i5j.com/bj/ershoufang/1.html'><h3>推荐</h3></a></li></ul></div>");
    assert!(empty5.is_empty());

    let html_5i5j_zu = r#"
    <div>北京租房 共找到81套房源</div>
    <ul class="er_list zuf_list">
      <li>
        <a data-href="https://m.5i5j.com/bj/zufang/90388875.html">
          <div class="img_con">
            <h2>整租·望京·望京西园一区·1室</h2>
            <p class="huxing">1室 1厅 1卫 <span></span>58.23㎡ <span></span>西南 <span></span>望京西园一区</p>
            <div class="jia zuf-jia"><p><i>5800</i> 元/月</p></div>
          </div>
        </a>
      </li>
    </ul>
    "#;
    let (r5, tot_z) = parse_5i5j_zu_page(html_5i5j_zu);
    assert_eq!(tot_z, 81);
    assert_eq!(r5.len(), 1);
    assert_eq!(r5[0].source, "5i5j_zu");
    assert_eq!(r5[0].monthly_rent, Some(5800.0));
    assert_eq!(r5[0].area_sqm, Some(58.23));

    let html_5i5j_xq = r#"
    <div class="xqimg_con">
      <div class="xq_gz" data-name="望京西园三区" data-id="348423" data-price="45589.19"></div>
      <h2>望京西园三区</h2>
      <p class="ting">朝阳望京 / 约2000年建成 / 板楼</p>
      <p class="sp_hui">在售<span class="sp_hei">59</span>套</p>
    </div>
    "#;
    let x5 = parse_5i5j_xiaoqu_page(html_5i5j_xq, "bj");
    assert_eq!(x5.len(), 1);
    assert_eq!(x5[0]["benchmark_price_sqm"], 45589.0);
    assert_eq!(x5[0]["esf_count"], 59);

    let html_ajk_rent = r#"
    <html><script>window.SSR_DATA = {"listData":{"code":0,"data":{"infolist":[
      {"houseId":"4868963628788738","title":"中海LOFT65平两房","price":"1500","unit":"元/月","subTitle":"2室·63.10㎡·中海寰宇天下(商住楼)·高新区"},
      {"houseId":"9999","title":"合租次卧便宜租","price":"600","unit":"元/月","subTitle":"1室·15㎡·中海寰宇天下·高新区"}
    ]}}};</script></html>
    "#;
    let rajk = parse_anjuke_rent_page(html_ajk_rent, "fz");
    assert_eq!(rajk.len(), 2);
    assert_eq!(rajk[0].source, "anjuke_zu");
    assert_eq!(rajk[0].area_sqm, Some(63.1));
    assert_eq!(rajk[0].monthly_rent, Some(1500.0));
    assert_eq!(rajk[0].excluded_reason, "");
    assert_eq!(rajk[1].excluded_reason, "shared_rent");

    let html_ajk_comm = r#"
    <a href="https://m.anjuke.com/fz/community/787914/" class="c-li-item">
      <img alt="中海寰宇天下" />
      <span>闽侯 高新区 2019建 16539 元/㎡ 115套在售</span>
    </a>
    "#;
    let xajk = parse_anjuke_community_page(html_ajk_comm);
    assert_eq!(xajk.len(), 1);
    assert_eq!(xajk[0]["name"], "中海寰宇天下");
    assert_eq!(xajk[0]["benchmark_price_sqm"], 16539.0);

    assert!(count_cities_for_source("fang") >= 600);
    assert!(count_cities_for_source("917fc") >= 200);
    assert_eq!(count_cities_for_source("5i5j"), 10);
    let bj = resolve_city("北京").unwrap();
    assert_eq!(bj.code_5i5j.as_deref(), Some("bj"));
    assert_eq!(bj.fc917_code.as_deref(), Some("bj"));
    let fz = resolve_city("福州").unwrap();
    assert_eq!(fz.fc917_code.as_deref(), Some("fz"));

    let cfg = SourceConfig {
        strategy: "invalid_mode".into(),
        priority: vec!["917fc".into()],
        enabled_sources: vec![],
        min_samples_before_fallback: 99,
    }
    .normalized();
    assert_eq!(cfg.strategy, "xingfuli");
    assert_eq!(cfg.priority[0], "917fc");
    assert_eq!(cfg.priority.len(), 7);
    assert_eq!(cfg.enabled_sources, vec!["xingfuli"]);
    assert_eq!(cfg.min_samples_before_fallback, 20);

    let bd = compute_source_breakdown(&[s917[0].clone(), r917[0].clone(), s5[0].clone()]);
    assert_eq!(bd["917fc"]["sale_valid"], 1);
    assert_eq!(bd["917fc"]["rent_valid"], 1);
    assert_eq!(bd["5i5j"]["sale_valid"], 1);
}

#[test]
fn test_source_config_persistence_in_db() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("src_cfg.db");
    let paths = AppPaths {
        root_dir: dir.path().to_path_buf(),
        data_dir: dir.path().to_path_buf(),
        db_path: db_path.clone(),
        log_dir: dir.path().join("logs"),
        frontend_dir: dir.path().join("frontend"),
        exe_path: dir.path().join("home-viewer.exe"),
    };
    let db = Database::open(&db_path).unwrap();
    let svc = HomeViewerService::from_db(db, paths);

    let def = svc.load_source_config();
    assert_eq!(def.strategy, "xingfuli");
    assert_eq!(
        def.priority,
        vec!["beike", "xingfuli", "fang", "917fc", "5i5j", "anjuke", "wuba"]
    );

    let updated = svc
        .update_source_config(&serde_json::json!({
            "strategy": "multi_merge",
            "priority": ["917fc", "fang", "5i5j", "anjuke"],
            "enabled_sources": ["fang", "917fc", "5i5j"],
            "min_samples_before_fallback": 5
        }))
        .unwrap();
    assert_eq!(updated["config"]["strategy"], "multi_merge");
    assert_eq!(updated["config"]["priority"][0], "917fc");
    assert_eq!(updated["config"]["min_samples_before_fallback"], 5);

    let reloaded = svc.load_source_config();
    assert_eq!(reloaded.strategy, "multi_merge");
    assert_eq!(reloaded.enabled_sources, vec!["fang", "917fc", "5i5j"]);
}

#[test]
fn test_telemetry_breakers_half_open_and_persistence() {
    use home_viewer_lib::http_client::HttpError;

    let dir = tempdir().unwrap();
    let db_path = dir.path().join("telemetry.db");
    let paths = AppPaths {
        root_dir: dir.path().to_path_buf(),
        data_dir: dir.path().to_path_buf(),
        db_path: db_path.clone(),
        log_dir: dir.path().join("logs"),
        frontend_dir: dir.path().join("frontend"),
        exe_path: dir.path().join("home-viewer.exe"),
    };
    let db = Database::open(&db_path).unwrap();
    let svc = HomeViewerService::from_db(db, paths.clone());

    assert_eq!(svc.sources.telemetry.can_attempt("917fc"), Ok(false));
    svc.sources
        .telemetry
        .record_error("917fc", &HttpError::Other("503 Service Unavailable".into()), 800);
    assert_eq!(svc.sources.telemetry.get_entry_json("917fc")["state"], "degraded");
    assert_eq!(svc.sources.telemetry.can_attempt("917fc"), Ok(false));

    svc.sources
        .telemetry
        .record_error("917fc", &HttpError::Other("timeout".into()), 15000);
    assert_eq!(svc.sources.telemetry.get_entry_json("917fc")["state"], "degraded");

    svc.sources
        .telemetry
        .record_error("917fc", &HttpError::Other("502 Bad Gateway".into()), 900);
    assert_eq!(svc.sources.telemetry.get_entry_json("917fc")["state"], "circuit_open");
    assert!(svc.sources.telemetry.can_attempt("917fc").is_err());

    svc.sources
        .telemetry
        .record_error("anjuke", &HttpError::Blocked("verifycode".into()), 300);
    assert_eq!(svc.sources.telemetry.get_entry_json("anjuke")["state"], "circuit_open");
    assert!(svc.sources.telemetry.can_attempt("anjuke").is_err());
    assert_eq!(svc.sources.telemetry.can_attempt("fang"), Ok(false));

    svc.persist_source_telemetry();
    let db2 = Database::open(&db_path).unwrap();
    let svc2 = HomeViewerService::from_db(db2, paths);
    assert_eq!(svc2.sources.telemetry.get_entry_json("anjuke")["state"], "circuit_open");
    assert_eq!(svc2.sources.telemetry.get_entry_json("917fc")["consecutive_errors"], 3);
    assert!(!svc2.sources.telemetry.recent_alerts(10).is_empty());

    svc2.sources
        .telemetry
        .set_cooldown_for_test("917fc", 1000, "test expired cooldown");
    assert_eq!(svc2.sources.telemetry.can_attempt("917fc"), Ok(true));
    assert_eq!(svc2.sources.telemetry.get_entry_json("917fc")["state"], "half_open");

    svc2.sources.telemetry.record_success("917fc", 5, 420);
    assert_eq!(svc2.sources.telemetry.get_entry_json("917fc")["state"], "healthy");
    assert_eq!(svc2.sources.telemetry.get_entry_json("917fc")["consecutive_errors"], 0);
}

#[test]
fn legacy_beike_gate_links_only_to_the_matching_listing_page() {
    use serde_json::json;
    let dir = tempdir().unwrap();
    let paths = AppPaths {
        root_dir: dir.path().into(),
        data_dir: dir.path().into(),
        db_path: dir.path().join("legacy.db"),
        log_dir: dir.path().join("logs"),
        frontend_dir: dir.path().join("frontend"),
        exe_path: dir.path().join("home-viewer.exe"),
    };
    let db = Database::open(&paths.db_path).unwrap();
    let community = db.create_community(make_comm()).unwrap();
    let at = "2026-12-08 09:47:33";
    let origin = format!("https://fz.zu.ke.com/zufang/rt200600000001rs{}/", "%E9%BE%99".repeat(7));
    let mut redirect = url::Url::parse("https://hip.ke.com/captcha").unwrap();
    redirect.query_pairs_mut().append_pair("location", &origin).append_pair("ext", "transient");
    let full = format!("SourceBlocked: Source gated by anti-bot/CAPTCHA/rate-limit (status=200, url={redirect})");
    assert!(full.chars().count() > 220);
    let short = format!("{}…", full.chars().take(220).collect::<String>());
    let snapshot = json!({"rent_fetch":{"attempts":[{"source":"beike","status":"blocked","error":full}]}});
    let conn = rusqlite::Connection::open(&paths.db_path).unwrap();
    conn.execute(
        "INSERT INTO daily_snapshots (community_id, snapshot_date, fetched_at, source_meta_json) VALUES (?1,'2026-12-08',?2,?3)",
        rusqlite::params![community.id.unwrap(), at, snapshot.to_string()],
    ).unwrap();
    let mut telemetry = json!({"entries":{"beike":{"source_id":"beike","state":"circuit_open",
        "last_error_at":at,"last_error":short}}, "updated_at":at, "alerts":[]});
    let recovered = |value: &serde_json::Value| {
        db.set_setting("source_health_telemetry", &value.to_string()).unwrap();
        HomeViewerService::from_db(db.clone(), paths.clone()).sources.telemetry.get_entry_json("beike")
    };
    assert_eq!(recovered(&telemetry)["verification_page"], origin);
    telemetry["entries"]["beike"]["last_error_at"] = json!("2026-12-08 09:46:00");
    assert!(recovered(&telemetry)["verification_page"].is_null());
    telemetry["entries"]["beike"]["last_error_at"] = json!(at);
    telemetry["entries"]["beike"]["verification_page"] = serde_json::Value::Null;
    assert!(recovered(&telemetry)["verification_page"].is_null());
}

#[test]
fn test_cross_source_dedup_and_single_source_isolation() {
    let mut comm = make_comm();
    comm.min_area = Some(60.0);
    comm.max_area = Some(120.0);
    comm.room_counts = vec![];
    comm.match_keywords = vec!["中海寰宇".to_string()];

    let mut s_fang = make_sale("esf_1", "中海寰宇天下", "精装两房", 89.2, 150.0, 16816.0, "2室1厅");
    s_fang.source = "fang_esf".into();

    let mut s_917 = make_sale("917_1", "中海寰宇", "麦田好房", 89.0, 150.0, 16854.0, "2室1厅1卫");
    s_917.source = "917fc_esf".into();

    let (snap_cross, _) = compute_daily_snapshot(
        &comm,
        "2026-12-07",
        "2026-12-07T17:30:00",
        vec![s_fang.clone(), s_917],
        vec![],
        SnapshotContext::default(),
    );
    assert_eq!(snap_cross.sale_count_valid, 1);
    assert_eq!(snap_cross.sale_count_deduped, 1);

    let mut s_fang2 = make_sale("esf_2", "中海寰宇天下", "精装双厅两房", 89.2, 150.0, 16816.0, "2室2厅");
    s_fang2.source = "fang_esf".into();

    let (snap_same, _) = compute_daily_snapshot(
        &comm,
        "2026-12-07",
        "2026-12-07T17:30:00",
        vec![s_fang, s_fang2],
        vec![],
        SnapshotContext::default(),
    );
    assert_eq!(snap_same.sale_count_valid, 2);
    assert_eq!(snap_same.sale_count_deduped, 0);
}

#[test]
fn test_fault_isolation_and_good_snapshot_protection() {
    use home_viewer_lib::sources::{RawSourcePool, SingleFetchRecord};

    let dir = tempdir().unwrap();
    let db_path = dir.path().join("protect.db");
    let paths = AppPaths {
        root_dir: dir.path().to_path_buf(),
        data_dir: dir.path().to_path_buf(),
        db_path: db_path.clone(),
        log_dir: dir.path().join("logs"),
        frontend_dir: dir.path().join("frontend"),
        exe_path: dir.path().join("home-viewer.exe"),
    };
    let db = Database::open(&db_path).unwrap();
    let svc = HomeViewerService::from_db(db, paths);

    let mut comm = make_comm();
    comm.id = None;
    comm.min_area = None;
    comm.max_area = None;
    comm.room_counts = vec![];
    let created = svc.db.create_community(comm).unwrap();
    let cid = created.id.unwrap();

    let mut pool_ok = RawSourcePool::default();
    pool_ok.sales.insert(
        ("fang".into(), "fz".into(), "中海寰宇".into(), "None_None".into()),
        SingleFetchRecord {
            listings: vec![],
            elapsed_ms: 450,
            raw_meta: serde_json::json!({}),
            error: Some("HTTP 503".into()),
            error_kind: Some("error".into()),
        },
    );
    let mut s917 = make_sale("917_s1", "中海寰宇天下", "中海寰宇直卖", 50.0, 100.0, 20000.0, "1室1厅");
    s917.source = "917fc_esf".into();
    pool_ok.sales.insert(
        ("917fc".into(), "fz".into(), "中海寰宇".into(), "all".into()),
        SingleFetchRecord {
            listings: vec![s917],
            elapsed_ms: 600,
            raw_meta: serde_json::json!({"source": "917fc/sell"}),
            error: None,
            error_kind: None,
        },
    );
    pool_ok.rents.insert(
        ("fang".into(), "fz".into(), "中海寰宇".into()),
        SingleFetchRecord {
            listings: vec![],
            elapsed_ms: 300,
            raw_meta: serde_json::json!({}),
            error: Some("SourceBlocked: captcha".into()),
            error_kind: Some("blocked".into()),
        },
    );
    let mut r917 = make_rent("917_r1", "中海寰宇天下", "中海寰宇整租", 50.0, 2500.0, "1室1厅");
    r917.source = "917fc_zu".into();
    pool_ok.rents.insert(
        ("917fc".into(), "fz".into(), "中海寰宇".into()),
        SingleFetchRecord {
            listings: vec![r917],
            elapsed_ms: 520,
            raw_meta: serde_json::json!({"source": "917fc/chuzu"}),
            error: None,
            error_kind: None,
        },
    );

    let cfg = SourceConfig {
        strategy: "core_first".into(),
        ..SourceConfig::default()
    };
    let r1 = svc
        .save_community_snapshot_from_pool(&created, &pool_ok, &cfg, "2026-12-07", "2026-12-07T17:30:00")
        .unwrap();
    assert_eq!(r1["status"], "ok");
    assert_eq!(r1["preserved_existing"], false);
    assert_eq!(r1["snapshot"]["sale_count_valid"], 1);
    assert_eq!(r1["snapshot"]["rent_count_valid"], 1);
    assert_eq!(r1["snapshot"]["annual_yield_pct"], 3.0);
    let sale_att = r1["snapshot"]["source_meta"]["sale_fetch"]["attempts"].as_array().unwrap();
    assert_eq!(sale_att.len(), 2);
    assert_eq!(sale_att[0]["status"], "error");
    assert_eq!(sale_att[1]["status"], "ok");

    let pool_all_fail = RawSourcePool::default();
    let r2 = svc
        .save_community_snapshot_from_pool(&created, &pool_all_fail, &cfg, "2026-12-07", "2026-12-07T17:45:00")
        .unwrap();
    assert_eq!(r2["preserved_existing"], true);
    assert_eq!(r2["status"], "ok");
    let stored = svc.db.get_snapshot(cid, "2026-12-07").unwrap().unwrap();
    assert_eq!(stored.status, "ok");
    assert_eq!(stored.annual_yield_pct, Some(3.0));
}

#[test]
fn test_xingfuli_beike_anjuke_sale_wuba_parsers_and_cookie_store() {
    use home_viewer_lib::anjuke::parse_58_anjuke_sale_page;
    use home_viewer_lib::beike::{
        parse_beike_esf_page, parse_beike_xiaoqu_page, parse_beike_zu_page,
    };
    use home_viewer_lib::cities::resolve_city;
    use home_viewer_lib::http_client::HttpError;
    use home_viewer_lib::xingfuli::{
        parse_xingfuli_rent_json, parse_xingfuli_sale_json, parse_xingfuli_xiaoqu_detail,
    };

    let xfl_sale_val = serde_json::json!({
        "data": {
            "total": 2,
            "has_more": false,
            "items": [
                {
                    "group_id": "100200300",
                    "display_title": "中海寰宇天下 精装南向三房",
                    "display_subtitle_list": ["3室2厅", "89.5㎡", "南", "中海寰宇天下"],
                    "display_price_number": "152",
                    "display_price_per_sqm": "16,983元/㎡",
                    "url": "/ershoufang/fz-100200300.html"
                },
                {
                    "group_id": "100200301",
                    "display_title": "法拍急售 中海寰宇天下",
                    "display_subtitle_list": ["3室1厅", "88.0㎡", "中海寰宇天下"],
                    "display_price_number": "110",
                    "url": "/ershoufang/fz-100200301.html"
                }
            ]
        }
    });
    let (xfl_sales, xfl_s_total, xfl_s_more) = parse_xingfuli_sale_json(&xfl_sale_val, "中海寰宇天下");
    assert_eq!(xfl_s_total, 2);
    assert!(!xfl_s_more);
    assert_eq!(xfl_sales.len(), 2);
    assert_eq!(xfl_sales[0].source, "xingfuli_esf");
    assert_eq!(xfl_sales[0].community_label, "中海寰宇天下");
    assert_eq!(xfl_sales[0].rooms, "3室2厅");
    assert_eq!(xfl_sales[0].total_price_wan, Some(152.0));
    assert_eq!(xfl_sales[0].unit_price_sqm, Some(16983.0));
    assert_eq!(xfl_sales[0].excluded_reason, "");
    assert_eq!(xfl_sales[1].excluded_reason, "foreclosure");

    let xfl_bj_sale = serde_json::json!({
        "data": {
            "total": 1,
            "has_more": false,
            "items": [{
                "group_id": "bj_1",
                "display_title": "4室2厅 望京西园(三区)",
                "display_subtitle_list": ["174平", "南北", "低楼层", "望京"],
                "display_price_number": "695",
                "url": "/ershoufang/bj-1.html"
            }]
        }
    });
    let (bj_sales, _, _) = parse_xingfuli_sale_json(&xfl_bj_sale, "望京西园(三区)");
    assert_eq!(bj_sales.len(), 1);
    assert_eq!(bj_sales[0].community_label, "望京西园(三区)");
    assert_eq!(bj_sales[0].area_sqm, Some(174.0));
    assert_eq!(bj_sales[0].rooms, "4室2厅");
    assert_eq!(bj_sales[0].url, "https://m.xflapp.com/ershoufang/bj-1.html");

    let xfl_legacy_sale = serde_json::json!({
        "data": {
            "total": 1,
            "has_more": false,
            "items": [{
                "group_id": "",
                "id": "7688647204428922915",
                "display_title": "中海寰宇天下 精装三房",
                "display_subtitle_list": ["3室2厅", "89.0㎡", "南", "中海寰宇天下"],
                "display_price_number": "148",
                "url": "/fz/ershoufang/7688647204428922915"
            }]
        }
    });
    let (legacy_sales, _, _) = parse_xingfuli_sale_json(&xfl_legacy_sale, "中海寰宇天下");
    assert_eq!(legacy_sales.len(), 1);
    assert_eq!(legacy_sales[0].source_listing_id, "xfl_s_7688647204428922915");
    assert_eq!(
        legacy_sales[0].url,
        "https://m.xflapp.com/ershoufang/fz-7688647204428922915.html"
    );

    let xfl_rent_val = serde_json::json!({
        "data": {
            "total": 2,
            "has_more": false,
            "items": [
                {
                    "id": "200300400",
                    "title": "整租·中海寰宇天下 2室1厅精装",
                    "display_subtitle_list": ["60.0㎡", "2室1厅", "南"],
                    "rent_price": 2400,
                    "rent_price_unit": "元/月",
                    "rental_type": 1
                },
                {
                    "id": "200300401",
                    "title": "合租·中海寰宇天下 主卧",
                    "display_subtitle_list": ["20.0㎡", "1室"],
                    "rent_price": 1100,
                    "rent_price_unit": "元/月",
                    "rental_type": 2
                }
            ]
        }
    });
    let (xfl_rents, _, _) = parse_xingfuli_rent_json(&xfl_rent_val, "fz", "中海寰宇天下");
    assert_eq!(xfl_rents.len(), 2);
    assert_eq!(xfl_rents[0].source, "xingfuli_zu");
    assert_eq!(xfl_rents[0].community_label, "中海寰宇天下");
    assert_eq!(xfl_rents[0].rent_mode, "整租");
    assert_eq!(xfl_rents[0].monthly_rent, Some(2400.0));
    assert_eq!(xfl_rents[0].rent_per_sqm_month, Some(40.0));
    assert_eq!(xfl_rents[0].excluded_reason, "");
    assert_eq!(xfl_rents[1].excluded_reason, "shared_rent");

    let xfl_detail_html = r##"<html><script>window.__SSR_DATA__={"data":{"loadersData":{"\"@neighborDetail_998877\"":{"data":{"neighborhood_info":{"name":"中海寰宇天下","district_name":"高新区","area_name":"高新区","building_years":"2018","address":"乌龙江大道88号"},"core_info":[{"id":"avg_month_up","val":-0.45}],"base_info":[{"attr":"建造年代","value":"2016年-2020年"},{"attr":"物业类型","value":"商住/住宅"},{"attr":"总户数","value":"6591"},{"attr":"物业费","value":"2.15-4.00元/平/月"}],"price_trend":[{"name":"本小区","values":[{"Price":1672700}]},{"name":"高新区","item_type":1,"values":[{"Price":1078200}]}],"price_category":{"price_left":{"price_num":"16727"}}}}}}};</script></html>"##;
    let xfl_bm = parse_xingfuli_xiaoqu_detail(
        xfl_detail_html,
        "998877",
        "https://m.xflapp.com/xiaoqu/fz-998877.html",
    )
    .unwrap();
    assert_eq!(xfl_bm.source, "xingfuli");
    assert_eq!(xfl_bm.community_name, "中海寰宇天下");
    assert_eq!(xfl_bm.benchmark_price_sqm, Some(16727.0));
    assert_eq!(xfl_bm.benchmark_mom_pct, Some(-0.45));
    assert_eq!(xfl_bm.bizcircle_price_sqm, Some(10782.0));
    assert_eq!(xfl_bm.build_year, "2016年-2020年");
    assert_eq!(xfl_bm.total_households, "6591户");
    assert_eq!(xfl_bm.property_fee, "2.15-4.00元/平/月");

    let bk_sale_html = r##"
    <ul class="sellListContent">
      <li class="clear">
        <div class="title"><a href="https://fz.ke.com/ershoufang/105100123456.html">中海寰宇天下 南北通透精装三房</a></div>
        <div class="positionInfo"><a href="/xiaoqu/123/">中海寰宇天下</a></div>
        <div class="houseInfo">3室2厅 | 88.5平米 | 南 | 精装 | 中楼层(共32层)</div>
        <div class="totalPrice"><span>155</span>万</div>
        <div class="unitPrice"><span>17,514元/平</span></div>
      </li>
    </ul>"##;
    let bk_sales = parse_beike_esf_page(bk_sale_html, "fz");
    assert_eq!(bk_sales.len(), 1);
    assert_eq!(bk_sales[0].source, "beike_esf");
    assert_eq!(bk_sales[0].community_label, "中海寰宇天下");
    assert_eq!(bk_sales[0].area_sqm, Some(88.5));
    assert_eq!(bk_sales[0].total_price_wan, Some(155.0));
    assert_eq!(bk_sales[0].unit_price_sqm, Some(17514.0));

    let bk_zu_html = r##"
    <div class="content__list">
      <div class="content__list--item" data-house_code="FZ1899001">
        <a class="content__list--item--aside" href="/zufang/FZ1899001.html"></a>
        <p class="content__list--item--title"><a href="/zufang/FZ1899001.html">整租·中海寰宇天下 2室1厅 南</a></p>
        <p class="content__list--item--des"><a href="/zufang/">高新区</a>-<a>中海寰宇天下</a><i>/</i>55.00㎡<i>/</i>南<i>/</i>2室1厅1卫</p>
        <span class="content__list--item-price"><em>2200</em> 元/月</span>
      </div>
    </div>"##;
    let bk_rents = parse_beike_zu_page(bk_zu_html, "fz");
    assert_eq!(bk_rents.len(), 1);
    assert_eq!(bk_rents[0].source, "beike_zu");
    assert_eq!(bk_rents[0].community_label, "中海寰宇天下");
    assert_eq!(bk_rents[0].area_sqm, Some(55.0));
    assert_eq!(bk_rents[0].monthly_rent, Some(2200.0));
    assert_eq!(bk_rents[0].rent_per_sqm_month, Some(40.0));

    let bk_xq_html = r##"
    <ul class="listContent">
      <li class="xiaoquListItem" data-id="351105678">
        <div class="title"><a href="https://fz.ke.com/xiaoqu/351105678/">中海寰宇天下</a></div>
        <div class="positionInfo"><a class="district">高新区</a><a class="bizcircle">橘园洲</a></div>
        <div class="totalPrice"><span>17200</span>元/m²</div>
      </li>
    </ul>"##;
    let bk_xqs = parse_beike_xiaoqu_page(bk_xq_html, "fz");
    assert_eq!(bk_xqs.len(), 1);
    assert_eq!(bk_xqs[0]["name"], "中海寰宇天下");
    assert_eq!(bk_xqs[0]["benchmark_price_sqm"], 17200.0);

    let ajk_58_sale_html = r##"
    <ul>
      <li class="item-wrap">
        <a href="https://m.anjuke.com/fz/sale/A987654321/">
          <img alt="中海寰宇天下3室2厅87.22㎡153万二手房图片" />
          <span class="content-title">满五唯一 精装拎包入住 近地铁</span>
          <div class="desc-wrap-community">
            <span class="content-desc">3室2厅</span>
            <span class="content-desc">87.22㎡</span>
            <span class="content-desc">南北</span>
          </div>
          <span class="content-price">153万</span>
          <span class="house-avg-price">17542元/㎡</span>
        </a>
      </li>
    </ul>"##;
    let ajk_sales = parse_58_anjuke_sale_page(
        ajk_58_sale_html,
        "anjuke_esf",
        "ajk_esf_",
        "m.anjuke.com",
    );
    assert_eq!(ajk_sales.len(), 1);
    assert_eq!(ajk_sales[0].source, "anjuke_esf");
    assert_eq!(ajk_sales[0].community_label, "中海寰宇天下");
    assert_eq!(ajk_sales[0].area_sqm, Some(87.22));
    assert_eq!(ajk_sales[0].total_price_wan, Some(153.0));
    assert_eq!(ajk_sales[0].unit_price_sqm, Some(17542.0));

    let wuba_html = ajk_58_sale_html.replace("m.anjuke.com/fz/sale/", "m.58.com/fz/ershoufang/");
    let wuba_sales = parse_58_anjuke_sale_page(&wuba_html, "wuba_esf", "58_esf_", "m.58.com");
    assert_eq!(wuba_sales.len(), 1);
    assert_eq!(wuba_sales[0].source, "wuba_esf");
    assert_eq!(wuba_sales[0].community_label, "中海寰宇天下");

    let dir = tempdir().unwrap();
    let db_path = dir.path().join("cookies.db");
    let paths = AppPaths {
        root_dir: dir.path().to_path_buf(),
        data_dir: dir.path().to_path_buf(),
        db_path: db_path.clone(),
        log_dir: dir.path().join("logs"),
        frontend_dir: dir.path().join("frontend"),
        exe_path: dir.path().join("home-viewer.exe"),
    };
    let db = Database::open(&db_path).unwrap();
    let svc = HomeViewerService::from_db(db, paths.clone());

    let fz = resolve_city("福州").unwrap();
    let plan = svc
        .sources
        .plan_sources(&SourceConfig::default(), "core_first", Some(&fz));
    assert!(plan.sources.iter().any(|s| s == "beike"));
    let err = HttpError::AuthRequired("login required".into());
    svc.sources.telemetry.record_error("beike", &err, 1);
    assert_eq!(
        svc.sources.telemetry.get_entry_json("beike")["state"],
        "needs_cookie"
    );

    let st1 = svc
        .update_source_cookie(&serde_json::json!({
            "source_id": "beike",
            "cookie": "Cookie: lianjia_token=2.00abcdef1234567890; ke_uuid=xyz98765\n"
        }))
        .unwrap();
    let bk_cat = st1["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "beike")
        .unwrap();
    assert_eq!(bk_cat["cookie_configured"], true);
    assert_eq!(bk_cat["health"], "ready");
    assert!(bk_cat["cookie_preview"].as_str().unwrap().contains('…'));
    assert!(!bk_cat["cookie_preview"]
        .as_str()
        .unwrap()
        .contains("1234567890"));
    assert!(svc.update_source_cookie(&serde_json::json!({
        "source_id": "beike", "cookie": "这是无效输入",
    })).is_err());

    let db2 = Database::open(&db_path).unwrap();
    let svc2 = HomeViewerService::from_db(db2, paths);
    assert!(svc2.sources.has_platform_cookie("beike"));
    assert!(!svc2.sources.has_platform_cookie("anjuke"));

    let st2 = svc2
        .update_source_cookie(&serde_json::json!({
            "source_id": "beike",
            "cookie": ""
        }))
        .unwrap();
    assert!(!svc2.sources.has_platform_cookie("beike"));
    let bk_cat2 = st2["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "beike")
        .unwrap();
    assert_eq!(bk_cat2["cookie_configured"], false);
    assert_eq!(bk_cat2["cookie_required"], false);
    assert_eq!(bk_cat2["health"], "ready");
}

#[test]
fn test_core_first_beike_xingfuli_with_supplement_fallback() {
    use home_viewer_lib::cities::resolve_city;
    use home_viewer_lib::sources::{RawSourcePool, SingleFetchRecord};

    let dir = tempdir().unwrap();
    let db_path = dir.path().join("core_first.db");
    let paths = AppPaths {
        root_dir: dir.path().to_path_buf(),
        data_dir: dir.path().to_path_buf(),
        db_path: db_path.clone(),
        log_dir: dir.path().join("logs"),
        frontend_dir: dir.path().join("frontend"),
        exe_path: dir.path().join("home-viewer.exe"),
    };
    let db = Database::open(&db_path).unwrap();
    let svc = HomeViewerService::from_db(db, paths);
    let fz = resolve_city("福州").unwrap();
    let default_cfg = SourceConfig::default();
    assert_eq!(default_cfg.strategy, "xingfuli");
    let cfg = SourceConfig {
        strategy: "core_first".into(),
        ..default_cfg
    };

    let plan_no_ck = svc
        .sources
        .plan_sources(&cfg, "core_first", Some(&fz));
    assert_eq!(plan_no_ck.initial_wave_len, 2);
    assert_eq!(&plan_no_ck.sources[..2], &["beike", "xingfuli"]);
    assert_eq!(plan_no_ck.sources[2], "fang");

    svc.sources.set_platform_cookie("beike", "lianjia_token=2.00test_cookie");
    let plan_ck = svc
        .sources
        .plan_sources(&cfg, "core_first", Some(&fz));
    assert_eq!(plan_ck.initial_wave_len, 2);
    assert_eq!(&plan_ck.sources[..2], &["beike", "xingfuli"]);
    assert_eq!(plan_ck.sources[2], "fang");

    let mut comm = make_comm();
    comm.min_area = None;
    comm.max_area = None;
    comm.room_counts = vec![];

    let mut pool_core_ok = RawSourcePool::default();
    let mut b1 = make_sale("bk_1", "中海寰宇天下", "贝壳1", 89.0, 155.0, 17415.0, "3室2厅");
    b1.source = "beike_esf".into();
    let mut b2 = make_sale("bk_2", "中海寰宇天下", "贝壳2", 95.0, 166.0, 17473.0, "3室2厅");
    b2.source = "beike_esf".into();
    let mut x1 = make_sale("xfl_1", "中海寰宇天下", "幸福里1", 105.0, 178.0, 16952.0, "3室2厅");
    x1.source = "xingfuli_esf".into();
    let mut x2 = make_sale("xfl_2", "中海寰宇天下", "幸福里2", 118.0, 200.0, 16949.0, "4室2厅");
    x2.source = "xingfuli_esf".into();
    let mut f1 = make_sale("fang_1", "中海寰宇天下", "房天下辅源", 75.0, 130.0, 17333.0, "2室1厅");
    f1.source = "fang_esf".into();

    pool_core_ok.sales.insert(
        ("beike".into(), "fz".into(), "中海寰宇".into(), "all".into()),
        SingleFetchRecord { listings: vec![b1.clone(), b2], elapsed_ms: 400, raw_meta: serde_json::json!({}), error: None, error_kind: None },
    );
    pool_core_ok.sales.insert(
        ("xingfuli".into(), "fz".into(), "中海寰宇".into(), "all".into()),
        SingleFetchRecord { listings: vec![x1, x2], elapsed_ms: 350, raw_meta: serde_json::json!({}), error: None, error_kind: None },
    );
    pool_core_ok.sales.insert(
        ("fang".into(), "fz".into(), "中海寰宇".into(), "None_None".into()),
        SingleFetchRecord { listings: vec![f1.clone()], elapsed_ms: 500, raw_meta: serde_json::json!({}), error: None, error_kind: None },
    );

    let assembled_a = svc.sources.assemble_for_community(&pool_core_ok, &comm, &cfg);
    assert_eq!(assembled_a.sale.sources_used, vec!["beike", "xingfuli"]);
    assert_eq!(assembled_a.sale.listings.len(), 4);

    let mut pool_deficit = RawSourcePool::default();
    pool_deficit.sales.insert(
        ("beike".into(), "fz".into(), "中海寰宇".into(), "all".into()),
        SingleFetchRecord { listings: vec![b1], elapsed_ms: 400, raw_meta: serde_json::json!({}), error: None, error_kind: None },
    );
    pool_deficit.sales.insert(
        ("xingfuli".into(), "fz".into(), "中海寰宇".into(), "all".into()),
        SingleFetchRecord { listings: vec![], elapsed_ms: 350, raw_meta: serde_json::json!({}), error: None, error_kind: None },
    );
    let mut f2 = make_sale("fang_2", "中海寰宇天下", "房天下辅源2", 80.0, 140.0, 17500.0, "2室2厅");
    f2.source = "fang_esf".into();
    pool_deficit.sales.insert(
        ("fang".into(), "fz".into(), "中海寰宇".into(), "None_None".into()),
        SingleFetchRecord { listings: vec![f1, f2], elapsed_ms: 500, raw_meta: serde_json::json!({}), error: None, error_kind: None },
    );

    let assembled_b = svc.sources.assemble_for_community(&pool_deficit, &comm, &cfg);
    assert_eq!(assembled_b.sale.sources_used, vec!["beike", "fang"]);
    assert_eq!(assembled_b.sale.listings.len(), 3);
}

#[test]
fn test_app_updater_check_download_sha256_and_apply_helper() {
    use home_viewer_lib::update::{
        detect_platform, normalize_version, parse_semver, parse_sha256sums,
        run_apply_update_helper, sha256_file, UpdateManager,
    };
    use std::fs;
    use std::thread;
    use tiny_http::{Header, Response, Server, StatusCode};

    assert_eq!(normalize_version("v0.2.3").unwrap(), "0.2.3");
    assert_eq!(parse_semver("1.12.0").unwrap(), (1, 12, 0));
    assert!(parse_semver("01.2.3").is_err());
    assert!(parse_semver("1.2").is_err());
    let sums = parse_sha256sums(
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  HomeViewer_0.2.0_windows-x64-portable.exe\n\
         bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb *HomeViewer_0.2.0_macos-arm64.dmg\n",
    );
    assert_eq!(
        sums.get("HomeViewer_0.2.0_windows-x64-portable.exe").map(|s| s.as_str()),
        Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    );
    assert_eq!(
        sums.get("HomeViewer_0.2.0_macos-arm64.dmg").map(|s| s.as_str()),
        Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
    );

    let dir = tempdir().unwrap();
    let payload_bytes = b"MZ-FAKE-HOME-VIEWER-v9.9.9-BINARY-PAYLOAD-FOR-TEST".to_vec();
    let payload_tmp = dir.path().join("payload.bin");
    fs::write(&payload_tmp, &payload_bytes).unwrap();
    let real_sha = sha256_file(&payload_tmp).unwrap();

    let platform = detect_platform();
    let asset_name = match platform.as_str() {
        "windows-x64" => "HomeViewer_9.9.9_windows-x64-portable.exe",
        "macos-arm64" => "HomeViewer_9.9.9_macos-arm64.app.tar.gz",
        "macos-x64" => "HomeViewer_9.9.9_macos-x64.app.tar.gz",
        _ => "HomeViewer_9.9.9_windows-x64-portable.exe",
    };

    let server = Server::http("127.0.0.1:0").unwrap();
    let addr = server.server_addr().to_ip().unwrap();
    let base_url = format!("http://{addr}");
    let base_for_srv = base_url.clone();
    let sha_for_srv = real_sha.clone();
    let payload_for_srv = payload_bytes.clone();
    let asset_for_srv = asset_name.to_string();

    let srv_handle = thread::spawn(move || {
        for req in server.incoming_requests() {
            let url = req.url().to_string();
            if url == "/stop" {
                let _ = req.respond(Response::from_string("bye"));
                break;
            }
            if url == "/releases/404" {
                let _ = req.respond(Response::from_string("{}").with_status_code(StatusCode(404)));
                continue;
            }
            if url == "/releases/same" {
                let body = serde_json::json!({
                    "tag_name": format!("v{}", env!("CARGO_PKG_VERSION")),
                    "html_url": format!("{base_for_srv}/rel/same"),
                    "published_at": "2026-12-07T00:00:00Z",
                    "body": "current release",
                    "assets": []
                })
                .to_string();
                let mut resp = Response::from_string(body);
                resp.add_header(Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]).unwrap());
                let _ = req.respond(resp);
                continue;
            }
            if url == "/releases/newer" || url == "/releases/tampered" {
                let sums_path = if url == "/releases/newer" {
                    "/dl/SHA256SUMS.txt"
                } else {
                    "/dl/SHA256SUMS_BAD.txt"
                };
                let body = serde_json::json!({
                    "tag_name": "v9.9.9",
                    "html_url": format!("{base_for_srv}/rel/v9.9.9"),
                    "published_at": "2026-12-08T00:00:00Z",
                    "body": "## What's New\n- Core-first Beike + Xingfuli\n- Settings & Updater",
                    "assets": [
                        {
                            "name": asset_for_srv,
                            "size": payload_for_srv.len(),
                            "browser_download_url": format!("{base_for_srv}/dl/{asset_for_srv}")
                        },
                        {
                            "name": "SHA256SUMS.txt",
                            "size": 128,
                            "browser_download_url": format!("{base_for_srv}{sums_path}")
                        }
                    ]
                })
                .to_string();
                let mut resp = Response::from_string(body);
                resp.add_header(Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]).unwrap());
                let _ = req.respond(resp);
                continue;
            }
            if url == "/dl/SHA256SUMS.txt" {
                let _ = req.respond(Response::from_string(format!("{sha_for_srv}  {asset_for_srv}\n")));
                continue;
            }
            if url == "/dl/SHA256SUMS_BAD.txt" {
                let _ = req.respond(Response::from_string(format!("{}  {asset_for_srv}\n", "0".repeat(64))));
                continue;
            }
            if url == format!("/dl/{asset_for_srv}") {
                let _ = req.respond(Response::from_data(payload_for_srv.clone()));
                continue;
            }
            let _ = req.respond(Response::from_string("not found").with_status_code(StatusCode(404)));
        }
    });

    let paths = AppPaths {
        root_dir: dir.path().to_path_buf(),
        data_dir: dir.path().to_path_buf(),
        db_path: dir.path().join("upd.db"),
        log_dir: dir.path().join("logs"),
        frontend_dir: dir.path().join("frontend"),
        exe_path: dir.path().join("home-viewer.exe"),
    };

    let m404 = UpdateManager::with_api_url(paths.clone(), format!("{base_url}/releases/404"), true);
    let st404 = m404.check().unwrap();
    assert_eq!(st404.state, "up_to_date");
    assert!(st404.error.is_none());

    let msame = UpdateManager::with_api_url(paths.clone(), format!("{base_url}/releases/same"), true);
    let stsame = msame.check().unwrap();
    assert_eq!(stsame.state, "up_to_date");

    let mnew = UpdateManager::with_api_url(paths.clone(), format!("{base_url}/releases/newer"), true);
    let st_chk = mnew.check().unwrap();
    assert_eq!(st_chk.latest_version.as_deref(), Some("9.9.9"));
    assert!(matches!(st_chk.state.as_str(), "available" | "unsupported"));
    assert!(st_chk.platform_supported);
    let st_dl = mnew.download().unwrap();
    assert_eq!(st_dl.state, "downloaded");
    assert!(st_dl.downloaded);
    assert!(st_dl.sha256_verified);
    assert_eq!(st_dl.downloaded_bytes, payload_bytes.len() as u64);

    let mbad = UpdateManager::with_api_url(paths.clone(), format!("{base_url}/releases/tampered"), true);
    let _ = mbad.check().unwrap();
    let err = mbad.download().unwrap_err();
    assert!(err.to_string().contains("SHA-256"));
    assert_eq!(mbad.status().state, "error");

    let target_exe = dir.path().join("fake-home-viewer.exe");
    fs::write(&target_exe, b"OLD_V010_BINARY").unwrap();
    let started_file = dir.path().join("helper.started");
    let log_file = dir.path().join("helper.log");
    run_apply_update_helper(
        std::process::id(),
        &payload_tmp,
        &target_exe,
        Some(&started_file),
        Some(&log_file),
        false,
    )
    .unwrap();
    assert!(started_file.is_file());
    assert_eq!(fs::read(&target_exe).unwrap(), payload_bytes);
    assert!(!target_exe.with_extension("exe.bak").exists());

    let _ = reqwest::blocking::get(format!("{base_url}/stop"));
    let _ = srv_handle.join();
}

#[test]
fn test_streaming_group_order_and_incremental_run_progress() {
    use home_viewer_lib::service::group_communities_for_streaming;

    let mut c1 = make_comm();
    c1.id = Some(1);
    c1.display_name = "中海寰宇 · 1室".into();
    c1.search_keyword = "中海寰宇".into();

    let mut c2 = make_comm();
    c2.id = Some(2);
    c2.display_name = "融侨外滩".into();
    c2.search_keyword = "融侨外滩".into();

    let mut c3 = make_comm();
    c3.id = Some(3);
    c3.display_name = "中海寰宇 · 住宅".into();
    c3.search_keyword = "中海寰宇".into();

    let groups = group_communities_for_streaming(&[c1, c2, c3]);
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].len(), 2);
    assert_eq!(groups[0][0].display_name, "中海寰宇 · 1室");
    assert_eq!(groups[0][1].display_name, "中海寰宇 · 住宅");
    assert_eq!(groups[1].len(), 1);
    assert_eq!(groups[1][0].display_name, "融侨外滩");

    let dir = tempdir().unwrap();
    let db = Database::open(dir.path().join("stream.db")).unwrap();
    let run_id = db.start_sync_run("desktop", 3).unwrap();
    db.update_sync_run_progress(run_id, 2, 0).unwrap();
    let runs = db.list_sync_runs(5).unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].status, "running");
    assert_eq!(runs[0].succeeded, 2);
    assert_eq!(runs[0].failed, 0);
    assert!(runs[0].summary.get("heartbeat_at").and_then(|v| v.as_str()).is_some());
}

#[test]
fn test_recover_interrupted_sync_runs_and_logging() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("recover.db");
    let paths = AppPaths {
        root_dir: dir.path().to_path_buf(),
        data_dir: dir.path().to_path_buf(),
        db_path: db_path.clone(),
        log_dir: dir.path().join("logs"),
        frontend_dir: dir.path().join("frontend"),
        exe_path: dir.path().join("home-viewer.exe"),
    };
    let db = Database::open(&db_path).unwrap();

    let id_desk = db.start_sync_run("desktop", 103).unwrap();
    let id_sched_fresh = db.start_sync_run("scheduled", 103).unwrap();
    let id_sched_stale = db.start_sync_run("scheduled", 103).unwrap();
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute(
            "UPDATE sync_runs SET started_at = '2026-01-01 00:00:00', summary_json = '{}' WHERE id = ?1",
            rusqlite::params![id_sched_stale],
        )
        .unwrap();
    }

    let svc = HomeViewerService::from_db(db, paths.clone());
    let rec_cli = svc
        .recover_stale_sync_runs(home_viewer_lib::db::SyncRecoveryPolicy::StaleOnly)
        .unwrap();
    assert_eq!(rec_cli, vec![id_sched_stale]);

    let rec_desk = svc
        .recover_stale_sync_runs(home_viewer_lib::db::SyncRecoveryPolicy::InterruptInteractiveAndStale)
        .unwrap();
    assert_eq!(rec_desk, vec![id_desk]);

    let runs = svc.db.list_sync_runs(10).unwrap();
    let by_id = |id: i64| runs.iter().find(|r| r.id == id).unwrap();
    assert_eq!(by_id(id_sched_stale).status, "interrupted");
    assert!(by_id(id_sched_stale).finished_at.is_some());
    assert_eq!(by_id(id_desk).status, "interrupted");
    assert!(by_id(id_desk).finished_at.is_some());
    assert_eq!(by_id(id_sched_fresh).status, "running");
    assert!(by_id(id_sched_fresh).finished_at.is_none());

    let log_txt = std::fs::read_to_string(paths.daily_log_path()).unwrap();
    assert!(log_txt.contains("Recovered 1 interrupted sync run(s)"));
    assert!(log_txt.contains(&format!("#{id_desk}")));
}

#[test]
fn test_three_phase_insights_briefing_webhook_and_room_cohorts() {
    use chrono::Local;
    use home_viewer_lib::models::BenchmarkInfo;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use tiny_http::{Response, Server};

    let dir = tempdir().unwrap();
    let db_path = dir.path().join("insights_e2e.db");
    let paths = AppPaths {
        root_dir: dir.path().to_path_buf(),
        data_dir: dir.path().to_path_buf(),
        db_path: db_path.clone(),
        log_dir: dir.path().join("logs"),
        frontend_dir: dir.path().join("frontend"),
        exe_path: dir.path().join("home-viewer.exe"),
    };
    let db = Database::open(&db_path).unwrap();
    let mut comm = make_comm();
    comm.display_name = "中海寰宇天下 · 住宅".into();
    comm.property_segment = "residential".into();
    comm.min_area = None;
    comm.max_area = None;
    comm.room_counts = vec![];
    let created = db.create_community(comm).unwrap();
    let cid = created.id.unwrap();

    let today = Local::now().date_naive();
    let d1 = (today - chrono::Duration::days(5)).format("%Y-%m-%d").to_string();
    let d2 = today.format("%Y-%m-%d").to_string();

    let bm = BenchmarkInfo {
        build_year: "2020年".into(),
        property_type: "普通住宅".into(),
        property_rights: "70年".into(),
        total_households: "1600户".into(),
        property_fee: "2.8元/㎡·月".into(),
        benchmark_price_sqm: Some(13800.0),
        ..Default::default()
    };

    let lj = home_viewer_lib::models::LianjiaSupplyInfo {
        sale_count: Some(36),
        rent_count: Some(24),
        deal_count: Some(12),
        ..Default::default()
    };

    let mut s1_sales = vec![
        make_sale("x1", "中海寰宇天下", "精装三房", 100.0, 155.0, 15500.0, "3室2厅"),
        make_sale("x2", "中海寰宇天下", "刚需两房", 80.0, 120.0, 15000.0, "2室1厅"),
        make_sale("x3", "中海寰宇天下", "一房地铁口", 50.0, 74.0, 14800.0, "1室1厅"),
        make_sale("x4", "中海寰宇天下", "南向三房", 105.0, 160.0, 15238.0, "3室2厅"),
        make_sale("x5", "中海寰宇天下", "高楼层两房", 82.0, 125.0, 15244.0, "2室2厅"),
    ];
    for r in &mut s1_sales {
        r.source = "xingfuli_esf".into();
    }
    let mut s1_rents = vec![
        make_rent("r1", "中海寰宇天下", "精装三房", 100.0, 4800.0, "3室2厅"),
        make_rent("r2", "中海寰宇天下", "刚需两房", 80.0, 4000.0, "2室1厅"),
        make_rent("r3", "中海寰宇天下", "一房整租", 50.0, 2700.0, "1室1厅"),
        make_rent("r4", "中海寰宇天下", "南向三房", 105.0, 5100.0, "3室2厅"),
        make_rent("r5", "中海寰宇天下", "高楼层两房", 82.0, 4100.0, "2室2厅"),
    ];
    for r in &mut s1_rents {
        r.source = "xingfuli_zu".into();
    }
    let (snap1, list1) = compute_daily_snapshot(
        &created,
        &d1,
        &format!("{d1}T09:00:00"),
        s1_sales,
        s1_rents.clone(),
        SnapshotContext {
            benchmark: Some(&bm),
            lianjia_benchmark: Some(&lj),
            extra_meta: None,
        },
    );
    db.save_snapshot(snap1, &list1).unwrap();

    let mut s2_sales = vec![
        make_sale("x1", "中海寰宇天下", "精装三房急售", 100.0, 128.0, 12800.0, "3室2厅"),
        make_sale("x2", "中海寰宇天下", "刚需两房", 80.0, 120.0, 15000.0, "2室1厅"),
        make_sale("x3", "中海寰宇天下", "一房地铁口", 50.0, 74.0, 14800.0, "1室1厅"),
        make_sale("x4", "中海寰宇天下", "南向三房", 105.0, 165.0, 15714.0, "3室2厅"),
        make_sale("x6", "中海寰宇天下", "新上两房", 84.0, 126.0, 15000.0, "2室2厅"),
    ];
    for r in &mut s2_sales {
        r.source = "xingfuli_esf".into();
    }
    let (snap2, list2) = compute_daily_snapshot(
        &created,
        &d2,
        &format!("{d2}T09:00:00"),
        s2_sales,
        s1_rents,
        SnapshotContext {
            benchmark: Some(&bm),
            lianjia_benchmark: Some(&lj),
            extra_meta: None,
        },
    );
    db.save_snapshot(snap2, &list2).unwrap();

    let svc = HomeViewerService::from_db(db, paths.clone());
    let ov = svc.get_overview(30).unwrap();
    let ins_sum = &ov["items"][0]["insights_summary"];
    assert!(ins_sum["total_score"].as_f64().unwrap() >= 75.0);
    assert_eq!(ins_sum["sample_confidence"], "high");
    assert_eq!(ins_sum["price_cut_count"], 1);
    assert!(ins_sum["bargain_count"].as_u64().unwrap() >= 1);
    assert_eq!(ins_sum["months_of_inventory"], 9.0);

    let comm_ins = svc.get_community_insights(cid).unwrap();
    assert_eq!(comm_ins["dynamics"]["new_sale_count"], 1);
    assert_eq!(comm_ins["dynamics"]["removed_sale_count"], 1);
    assert_eq!(comm_ins["dynamics"]["price_hike_count"], 1);
    assert_eq!(comm_ins["dynamics"]["price_cuts"][0]["days_on_market"], 6);
    assert_eq!(comm_ins["room_breakdown"].as_array().unwrap().len(), 3);
    assert!(comm_ins["leverage"]["target_buy_unit_for_yield"].as_f64().unwrap() > 0.0);

    let server = Server::http("127.0.0.1:0").unwrap();
    let addr = server.server_addr().to_ip().unwrap();
    let received: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let recv_clone = Arc::clone(&received);
    let handle = thread::spawn(move || {
        if let Ok(mut req) = server.recv() {
            let mut buf = String::new();
            let _ = req.as_reader().read_to_string(&mut buf);
            *recv_clone.lock().unwrap() = Some(buf);
            let _ = req.respond(Response::from_string("{\"ok\":true}"));
        }
    });

    svc.update_alert_config(&serde_json::json!({
        "enabled": true,
        "desktop_notify": false,
        "min_net_yield_pct": 3.5,
        "min_price_drop_pct": 5.0,
        "min_bargain_discount_pct": 10.0,
        "webhook_url": format!("http://{addr}/hook")
    }))
    .unwrap();
    svc.update_leverage_params(&serde_json::json!({
        "down_payment_pct": 25.0,
        "mortgage_rate_pct": 2.95,
        "loan_years": 25,
        "target_net_yield_pct": 3.8
    }))
    .unwrap();

    let (briefing, delivery) = svc
        .evaluate_and_record_briefing("scheduled", true, false)
        .unwrap();
    handle.join().unwrap();

    assert!(briefing.alert_count >= 2);
    assert_eq!(delivery["ok"], true);
    assert!(delivery["webhook"].as_str().unwrap().starts_with("ok:"));
    let hook_body = received.lock().unwrap().clone().expect("webhook should receive POST");
    assert!(hook_body.contains("中海寰宇天下"));

    let persisted = svc.db.list_market_briefings(5).unwrap();
    assert_eq!(persisted.len(), 1);
    assert!(persisted[0]["alert_count"].as_i64().unwrap() >= 2);

    let reloaded = HomeViewerService::from_db(Database::open(&db_path).unwrap(), paths);
    assert_eq!(reloaded.load_alert_config().min_net_yield_pct, 3.5);
    assert_eq!(reloaded.load_leverage_params().down_payment_pct, 25.0);
    let market = reloaded.get_market_insights().unwrap();
    assert_eq!(market["top_assets"].as_array().unwrap().len(), 1);
}
