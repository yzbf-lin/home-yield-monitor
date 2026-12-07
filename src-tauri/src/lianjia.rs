use crate::cities::CityInfo;
use crate::fang::percent_encode_utf8;
use crate::http_client::PoliteHttpClient;
use crate::models::LianjiaSupplyInfo;
use serde_json::Value;
use std::sync::Arc;

pub struct LianjiaCollector {
    http: Arc<PoliteHttpClient>,
}

impl LianjiaCollector {
    pub fn new(http: Arc<PoliteHttpClient>) -> Self {
        Self { http }
    }

    fn query_host(
        &self,
        domain: &str,
        provider: &str,
        lj_code: &str,
        lj_city_id: i64,
        kw_q: &str,
    ) -> Option<LianjiaSupplyInfo> {
        let mut info = LianjiaSupplyInfo {
            provider: provider.to_string(),
            ..Default::default()
        };
        let mut found_any = false;

        for channel in ["ershoufang", "zufang", "chengjiao"] {
            let url = format!(
                "https://{lj_code}.{domain}/api/headerSearch?channel={channel}&cityId={lj_city_id}&keyword={kw_q}"
            );
            let Ok(resp) = self.http.get(&url, false) else {
                continue;
            };
            if resp.status != 200 {
                continue;
            }
            let Ok(payload) = serde_json::from_str::<Value>(&resp.text) else {
                continue;
            };
            // Lianjia returns data.data.result; Beike returns data.result
            let results = payload
                .get("data")
                .and_then(|d| d.get("data").and_then(|dd| dd.get("result")).or_else(|| d.get("result")))
                .and_then(|r| r.as_array());
            let Some(results) = results else {
                continue;
            };
            let Some(top) = results.first() else {
                continue;
            };
            found_any = true;

            if info.title.is_empty() {
                if let Some(t) = top.get("title").and_then(|v| v.as_str()) {
                    info.title = t.split('(').next().unwrap_or("").trim().to_string();
                }
            }
            if info.region.is_empty() {
                if let Some(r) = top.get("region").and_then(|v| v.as_str()) {
                    info.region = r.to_string();
                }
            }
            if info.community_id.is_empty() {
                if let Some(cid) = top.get("communityId") {
                    info.community_id = match cid {
                        Value::String(s) => s.clone(),
                        Value::Number(n) => n.to_string(),
                        _ => String::new(),
                    };
                }
            }
            if let Some(cnt) = top.get("count").and_then(|v| v.as_i64()) {
                match channel {
                    "ershoufang" => info.sale_count = Some(cnt),
                    "zufang" => info.rent_count = Some(cnt),
                    "chengjiao" => info.deal_count = Some(cnt),
                    _ => {}
                }
            }
        }

        if found_any {
            Some(info)
        } else {
            None
        }
    }

    pub fn fetch_supply_info(
        &self,
        city_info: Option<&CityInfo>,
        keyword: &str,
    ) -> Option<LianjiaSupplyInfo> {
        let city = city_info?;
        let lj_code = city.lianjia_code.as_deref()?;
        let lj_city_id = city.lianjia_city_id?;
        let kw_q = percent_encode_utf8(keyword.trim());

        let lj = self.query_host("lianjia.com", "lianjia", lj_code, lj_city_id, &kw_q);
        // Supplement from Beike (ke.com) when Lianjia has no match or misses sale/deal counts
        let need_ke = match &lj {
            None => true,
            Some(info) => info.sale_count.is_none() && info.deal_count.is_none(),
        };
        if !need_ke {
            return lj;
        }
        let ke = self.query_host("ke.com", "beike", lj_code, lj_city_id, &kw_q);
        match (lj, ke) {
            (Some(mut a), Some(b)) => {
                if a.sale_count.is_none() {
                    a.sale_count = b.sale_count;
                }
                if a.rent_count.is_none() {
                    a.rent_count = b.rent_count;
                }
                if a.deal_count.is_none() {
                    a.deal_count = b.deal_count;
                }
                if a.title.is_empty() {
                    a.title = b.title;
                }
                if a.region.is_empty() {
                    a.region = b.region;
                }
                a.provider = "lianjia+beike".to_string();
                Some(a)
            }
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }
}
