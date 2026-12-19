use crate::{game::GameAdapter, models::PricePoint};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq)]
pub struct NormalizedTradeListing {
    pub item_id: String,
    pub listing_id: String,
    pub tab_name: String,
    pub x: u8,
    pub y: u8,
    pub width: u8,
    pub height: u8,
    pub name: String,
    pub type_line: String,
    pub icon_url: Option<String>,
    pub stack_size: u32,
    pub price: PricePoint,
    pub indexed_at: Option<DateTime<Utc>>,
    pub raw_json: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TradeSyncResult {
    pub listings: Vec<NormalizedTradeListing>,
    pub total_reported: u32,
    /// Search coverage was incomplete. Do not infer removals from this snapshot.
    pub truncated: bool,
    pub next_allowed_at: Option<DateTime<Utc>>,
}

pub(super) fn search_payload(
    adapter: &dyn GameAdapter,
    account: &str,
    sort: Value,
    cursor: Option<(&str, f64)>,
) -> Value {
    let mut filters = json!({
        "account": { "input": account },
        "collapse": { "option": "false" }
    });
    if let Some((currency, min)) = cursor {
        filters["price"] = json!({ "option": currency, "min": min });
    }
    json!({
        "query": {
            "status": { "option": adapter.trade_status() },
            "stats": [{ "type": "and", "filters": [] }],
            "filters": { "trade_filters": { "filters": filters } }
        },
        "sort": sort
    })
}

#[derive(Deserialize)]
pub(super) struct SearchResponse {
    pub id: String,
    pub result: Vec<String>,
    pub total: u32,
    #[serde(default)]
    pub inexact: bool,
}

#[derive(Deserialize)]
pub(super) struct FetchResponse {
    // Decode independently so a malformed row cannot discard a whole batch.
    pub result: Vec<Value>,
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty())
}

fn cell(value: &Value) -> Option<u8> {
    value.as_u64()?.try_into().ok()
}

impl NormalizedTradeListing {
    pub(super) fn parse(row: &Value, observed_at: DateTime<Utc>) -> Option<Self> {
        let listing = &row["listing"];
        let item = row["item"].as_object()?;
        let stash = &listing["stash"];
        let price = &listing["price"];
        let listing_id = text(&row["id"])?;
        let dimension = |key: &str| item.get(key).and_then(cell).filter(|&x| x > 0).unwrap_or(1);
        Some(Self {
            item_id: item
                .get("id")
                .and_then(text)
                .unwrap_or(listing_id)
                .to_owned(),
            listing_id: listing_id.to_owned(),
            tab_name: text(&stash["name"])?.to_owned(),
            x: cell(&stash["x"])?,
            y: cell(&stash["y"])?,
            width: dimension("w"),
            height: dimension("h"),
            name: item
                .get("name")
                .and_then(text)
                .unwrap_or_default()
                .to_owned(),
            type_line: item
                .get("typeLine")
                .and_then(text)
                .unwrap_or_default()
                .to_owned(),
            icon_url: item.get("icon").and_then(text).map(str::to_owned),
            stack_size: item
                .get("stackSize")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .filter(|&n| n > 0)
                .unwrap_or(1),
            price: PricePoint {
                amount: price["amount"]
                    .as_f64()
                    .filter(|n| n.is_finite() && *n > 0.)?,
                currency: text(&price["currency"])?.to_owned(),
                observed_at,
            },
            indexed_at: text(&listing["indexed"]).and_then(|s| s.parse().ok()),
            raw_json: row.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_rows_and_optional_fields() {
        let row = json!({
            "id": "abc", "item": {"w": -3, "stackSize": "bad"},
            "listing": {
                "stash": {"name": "Shop", "x": 0, "y": 3},
                "price": {"amount": 1.5, "currency": "divine"},
                "indexed": "invalid"
            }
        });
        let now = Utc::now();
        let item = NormalizedTradeListing::parse(&row, now).unwrap();
        assert_eq!(item.item_id, "abc");
        assert_eq!((item.width, item.height, item.stack_size), (1, 1, 1));
        assert_eq!((item.icon_url, item.indexed_at), (None, None));
        assert_eq!(item.price.observed_at, now);
        for (path, bad) in [
            ("/listing/price", Value::Null),
            ("/listing/price/amount", json!(0)),
            ("/listing/price/amount", json!("1")),
            ("/listing/price/currency", json!("")),
            ("/listing/stash/x", json!(-1)),
            ("/listing/stash/y", json!(256)),
            ("/listing/stash", Value::Null),
            ("/item", Value::Null),
        ] {
            let mut broken = row.clone();
            *broken.pointer_mut(path).unwrap() = bad;
            assert!(
                NormalizedTradeListing::parse(&broken, now).is_none(),
                "{path}"
            );
        }
    }
}
