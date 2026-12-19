//! IPC contracts mirrored in src/types/ipc.ts. All timestamps are UTC (RFC 3339).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Game used for adapter dispatch and partitioning local shop history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GameId {
    Poe2,
    Poe1,
}

/// Local settings. The public account name includes its discriminator.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    pub game: GameId,
    pub league: String,
    pub account_name: String,
    pub client_txt_path: Option<String>,
    pub sync_interval_secs: u32,
    pub overlay_enabled: bool,
    pub calibration: GridCalibration,
    pub currency_styles: Vec<CurrencyStyle>,
    pub decay_rules: Vec<DecayRule>,
}

/// Shop regions relative to the game client. Confirm the grid before drawing badges.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GridCalibration {
    pub grid: NormalizedRect,
    pub title: NormalizedRect,
    pub columns: u8,
    pub rows: u8,
    pub confirmed: bool,
}

/// Top-left origin and extents as fractions of client width and height (0 to 1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Presentation for a trade currency ID, including a CSS hex badge color.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrencyStyle {
    pub currency: String,
    pub label: String,
    pub color: String,
}

/// Price reduction from the current ask after a threshold of unchanged hours.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecayRule {
    pub after_hours: u32,
    pub discount_percent: f64,
    pub tier: StalenessTier,
}

/// One listing. Coordinates are zero-based cells and dimensions are cell counts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopItem {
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
    pub first_seen_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    pub last_price_change_at: DateTime<Utc>,
    pub suggestion: Option<PriceSuggestion>,
}

/// A listing price in trade currency units at a UTC observation time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PricePoint {
    pub amount: f64,
    pub currency: String,
    pub observed_at: DateTime<Utc>,
}

/// Advisory price in the same currency as the listing. Never applied automatically.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PriceSuggestion {
    pub amount: f64,
    pub currency: String,
    pub tier: StalenessTier,
    pub reason: String,
}

/// Age category of the current price.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StalenessTier {
    Fresh,
    Aging,
    Stale,
    VeryStale,
}

/// Grid dimensions for a named shop tab.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabLayout {
    pub name: String,
    pub columns: u8,
    pub rows: u8,
}

/// Complete rendering input. Badge coordinates are relative to the active grid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayState {
    pub visibility: ShopVisibility,
    pub window: Option<WindowRect>,
    pub calibration: GridCalibration,
    pub active_tab: Option<TabLayout>,
    pub badges: Vec<OverlayItemBadge>,
    pub pending_cells: Vec<PendingCell>,
    pub sync: SyncStatus,
}

/// Compact listing projection for the overlay, anchored at the top-left cell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayItemBadge {
    pub item_id: String,
    pub x: u8,
    pub y: u8,
    pub width: u8,
    pub height: u8,
    pub price: PricePoint,
    pub tier: StalenessTier,
    pub suggestion: Option<PriceSuggestion>,
}

/// Occupied cell awaiting a matching trade listing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingCell {
    pub x: u8,
    pub y: u8,
    pub detected_at: DateTime<Utc>,
}

/// Current public trade sync state, including rate-limit or retry deadlines.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub in_progress: bool,
    pub last_success_at: Option<DateTime<Utc>>,
    pub next_attempt_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub offline: bool,
}

/// Passive detection result. Only visible permits shop badges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShopVisibility {
    Unknown,
    Hidden,
    Visible,
}

/// Game client bounds in physical screen pixels. Secondary displays can have negative origins.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Last known shop contents for one game, league and public account.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopSnapshot {
    pub game: GameId,
    pub league: String,
    pub account_name: String,
    pub captured_at: DateTime<Utc>,
    pub tabs: Vec<TabLayout>,
    pub items: Vec<ShopItem>,
    pub sync: SyncStatus,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};

    const TIME: &str = "2026-12-19T12:00:00Z";

    fn assert_wire_format<T: DeserializeOwned + Serialize>(wire: Value) {
        let decoded: T = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), wire);
    }

    fn calibration() -> Value {
        json!({
            "grid": {"x": 0.1, "y": 0.2, "width": 0.3, "height": 0.6},
            "title": {"x": 0.1, "y": 0.1, "width": 0.3, "height": 0.1},
            "columns": 12, "rows": 12, "confirmed": true
        })
    }

    fn sync() -> Value {
        json!({
            "inProgress": false, "lastSuccessAt": TIME, "nextAttemptAt": null,
            "lastError": null, "offline": false
        })
    }

    #[test]
    fn config_round_trip() {
        assert_wire_format::<AppConfig>(json!({
            "game": "poe2", "league": "Standard", "accountName": "Example#1234",
            "clientTxtPath": null, "syncIntervalSecs": 300, "overlayEnabled": false,
            "calibration": calibration(),
            "currencyStyles": [{"currency": "divine", "label": "Div", "color": "#ffcc00"}],
            "decayRules": [{"afterHours": 72, "discountPercent": 15.0, "tier": "veryStale"}]
        }));
    }

    #[test]
    fn shop_snapshot_round_trip() {
        assert_wire_format::<ShopSnapshot>(json!({
            "game": "poe1", "league": "Standard", "accountName": "Example#1234",
            "capturedAt": TIME, "tabs": [{"name": "Shop", "columns": 24, "rows": 24}],
            "items": [{
                "itemId": "i", "listingId": "l", "tabName": "Shop",
                "x": 0, "y": 3, "width": 2, "height": 2,
                "name": "", "typeLine": "Boots", "iconUrl": null, "stackSize": 1,
                "price": {"amount": 10.0, "currency": "chaos", "observedAt": TIME},
                "indexedAt": null, "firstSeenAt": TIME, "lastSeenAt": TIME,
                "lastPriceChangeAt": TIME, "suggestion": null
            }],
            "sync": sync()
        }));
    }

    #[test]
    fn overlay_round_trip() {
        assert_wire_format::<OverlayState>(json!({
            "visibility": "visible", "window": {"x": -1920, "y": 0, "width": 1920, "height": 1080},
            "calibration": calibration(), "activeTab": {"name": "Shop", "columns": 12, "rows": 12},
            "badges": [{
                "itemId": "i", "x": 0, "y": 1, "width": 1, "height": 1,
                "price": {"amount": 2.5, "currency": "divine", "observedAt": TIME},
                "tier": "stale",
                "suggestion": {"amount": 2.0, "currency": "divine", "tier": "stale", "reason": "Age"}
            }],
            "pendingCells": [{"x": 1, "y": 2, "detectedAt": TIME}],
            "sync": sync()
        }));
    }
}
