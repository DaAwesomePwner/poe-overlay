//! Local SQLite listing ledger and offline snapshots.

mod db;

use crate::models::{PricePoint, ShopSnapshot};
use chrono::{DateTime, Utc};
pub use db::ShopDb;
use serde::Serialize;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, StorageError>;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("Unsupported shop database schema version {0}")]
    UnsupportedVersion(i64),
    #[error("Snapshot predates the last successful sync")]
    OlderSnapshot,
    #[error("Missing or duplicate item ID or invalid price for item {0:?}")]
    InvalidListing(String),
}

#[derive(Debug, Clone)]
pub struct IncomingListing {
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

/// Counts describe independent events. A returning item can also be repriced.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconcileReport {
    pub snapshot: ShopSnapshot,
    pub inserted: usize,
    pub repriced: usize,
    pub relisted: usize,
    pub disappeared: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisappearedItem {
    pub item_id: String,
    pub tab_name: String,
    pub x: u8,
    pub y: u8,
    pub price: PricePoint,
    pub last_seen_at: DateTime<Utc>,
    pub disappeared_at: DateTime<Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{GameId, StalenessTier};
    use crate::pricing::{default_config, default_decay_rules};
    use chrono::Duration;

    const GAME: GameId = GameId::Poe2;
    const LEAGUE: &str = "Standard";
    const ACCOUNT: &str = "Example#1234";

    fn at(hour: i64) -> DateTime<Utc> {
        DateTime::UNIX_EPOCH + Duration::hours(hour) + Duration::nanoseconds(123)
    }

    fn listing(hour: i64) -> IncomingListing {
        IncomingListing {
            item_id: "id".into(),
            listing_id: "listing".into(),
            tab_name: "Shop".into(),
            x: 1,
            y: 3,
            width: 2,
            height: 2,
            name: "Example".into(),
            type_line: "Boots".into(),
            icon_url: Some("icon".into()),
            stack_size: 1,
            price: PricePoint {
                amount: 20.0,
                currency: "exalted".into(),
                observed_at: at(hour),
            },
            indexed_at: Some(at(-1)),
            raw_json: "{}".into(),
        }
    }

    fn poll(db: &mut ShopDb, hour: i64, items: &[IncomingListing]) -> Result<ReconcileReport> {
        db.reconcile_snapshot(
            GAME,
            LEAGUE,
            ACCOUNT,
            at(hour),
            items,
            &default_decay_rules(),
        )
    }

    fn history(db: &ShopDb) -> Vec<PricePoint> {
        db.load_price_history(GAME, LEAGUE, ACCOUNT, "id").unwrap()
    }

    #[test]
    fn first_poll_and_repricing_preserve_identity_and_only_record_changes() {
        let mut db = ShopDb::open_in_memory().unwrap();
        assert!(
            db.load_active_snapshot(GAME, LEAGUE, ACCOUNT, &[], at(0))
                .unwrap()
                .is_none()
        );
        let report = poll(&mut db, 0, &[listing(0)]).unwrap();
        assert_eq!(
            (report.inserted, report.repriced, report.disappeared),
            (1, 0, 0)
        );
        let snapshot = report.snapshot;
        assert_eq!(snapshot.tabs[0].columns, 12);
        assert!(!snapshot.sync.offline);
        assert_eq!(snapshot.items[0].indexed_at, Some(at(-1)));
        assert_eq!(snapshot.items[0].first_seen_at, at(0));
        assert_eq!(history(&db), [listing(0).price]);

        let unchanged = poll(&mut db, 24, &[listing(24)]).unwrap();
        assert_eq!(
            unchanged.snapshot.items[0]
                .suggestion
                .as_ref()
                .unwrap()
                .tier,
            StalenessTier::Aging
        );
        let mut lower = listing(25);
        lower.price.amount = 15.0;
        let mut converted = lower.clone();
        converted.price.currency = "chaos".into();
        converted.price.observed_at = at(26);
        for (hour, item) in [(25, &lower), (26, &converted)] {
            let report = poll(&mut db, hour, std::slice::from_ref(item)).unwrap();
            assert_eq!(report.repriced, 1);
            let current = &report.snapshot.items[0];
            assert_eq!(current.first_seen_at, at(0));
            assert_eq!(current.last_price_change_at, at(hour));
            assert!(current.suggestion.is_none());
        }
        assert_eq!(
            history(&db),
            [listing(0).price, lower.price, converted.price]
        );
    }

    #[test]
    fn move_disappear_and_return_keep_last_slot_and_price_age() {
        let mut db = ShopDb::open_in_memory().unwrap();
        poll(&mut db, 0, &[listing(0)]).unwrap();
        let mut moved = listing(1);
        moved.tab_name = "Sale".into();
        moved.x = 7;
        moved.y = 5;
        moved.indexed_at = None;
        let report = poll(&mut db, 1, std::slice::from_ref(&moved)).unwrap();
        assert_eq!(report.repriced, 0);
        assert_eq!(report.snapshot.items[0].last_price_change_at, at(0));
        assert_eq!(history(&db).len(), 1);

        assert_eq!(poll(&mut db, 2, &[]).unwrap().disappeared, 1);
        assert_eq!(poll(&mut db, 3, &[]).unwrap().disappeared, 0);
        let empty = db
            .load_active_snapshot(GAME, LEAGUE, ACCOUNT, &[], at(6))
            .unwrap()
            .unwrap();
        assert_eq!(empty.captured_at, at(3));
        assert!(empty.items.is_empty() && empty.tabs.is_empty());
        let absent = db.load_disappeared_items(GAME, LEAGUE, ACCOUNT).unwrap();
        assert_eq!(
            absent,
            [DisappearedItem {
                item_id: moved.item_id,
                tab_name: moved.tab_name,
                x: 7,
                y: 5,
                price: moved.price,
                last_seen_at: at(1),
                disappeared_at: at(2),
            }]
        );

        let mut back = listing(4);
        back.listing_id = "new".into();
        back.price.amount += 0.0000005;
        let report = poll(&mut db, 4, &[back]).unwrap();
        assert_eq!(
            (report.relisted, report.inserted, report.repriced),
            (1, 0, 0)
        );
        let item = &report.snapshot.items[0];
        assert_eq!(item.first_seen_at, at(0));
        assert_eq!(item.last_price_change_at, at(0));
        assert_eq!(item.listing_id, "new");
        assert_eq!(history(&db), [listing(0).price]);
        assert!(
            db.load_disappeared_items(GAME, LEAGUE, ACCOUNT)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn partial_turnover_at_equal_timestamp_only_removes_missing_items() {
        let mut db = ShopDb::open_in_memory().unwrap();
        let mut other = listing(0);
        other.item_id = "other".into();
        other.x = 5;
        poll(&mut db, 0, &[listing(0), other]).unwrap();
        let report = poll(&mut db, 0, &[listing(0)]).unwrap();
        assert_eq!(report.disappeared, 1);
        assert_eq!(report.snapshot.items.len(), 1);
        assert_eq!(report.snapshot.items[0].item_id, "id");
        assert_eq!(history(&db).len(), 1);
        let missing = db.load_disappeared_items(GAME, LEAGUE, ACCOUNT).unwrap();
        assert_eq!(missing[0].item_id, "other");
    }

    #[test]
    fn rejected_poll_rolls_back_previous_writes_and_history() {
        let mut db = ShopDb::open_in_memory().unwrap();
        poll(&mut db, 1, &[listing(1)]).unwrap();
        let mut changed = listing(2);
        changed.price.amount = 2.0;
        assert!(matches!(
            poll(&mut db, 2, &[changed.clone(), changed]),
            Err(StorageError::InvalidListing(_))
        ));
        assert!(matches!(
            poll(&mut db, 0, &[]),
            Err(StorageError::OlderSnapshot)
        ));
        assert_eq!(history(&db), [listing(1).price]);
        let saved = db
            .load_active_snapshot(GAME, LEAGUE, ACCOUNT, &[], at(3))
            .unwrap()
            .unwrap();
        assert_eq!(saved.captured_at, at(1));
        assert_eq!(saved.items[0].price, listing(1).price);
    }

    #[test]
    fn identical_ids_in_other_shops_are_isolated() {
        let mut db = ShopDb::open_in_memory().unwrap();
        poll(&mut db, 0, &[listing(0)]).unwrap();
        for (game, league, account) in [
            (GameId::Poe1, LEAGUE, ACCOUNT),
            (GAME, "Hardcore", ACCOUNT),
            (GAME, LEAGUE, "Other"),
        ] {
            let mut other = listing(1);
            if game == GameId::Poe1 {
                other.x = 13;
            }
            let report = db
                .reconcile_snapshot(game, league, account, at(1), &[other], &[])
                .unwrap();
            assert_eq!(report.inserted, 1);
            if game == GameId::Poe1 {
                assert_eq!(report.snapshot.tabs[0].columns, 24);
            }
            assert_eq!(poll(&mut db, 1, &[]).unwrap().snapshot.items.len(), 0);
            let saved = db
                .load_active_snapshot(game, league, account, &[], at(2))
                .unwrap()
                .unwrap();
            assert_eq!(saved.items[0].first_seen_at, at(1));
        }
        assert_eq!(history(&db), [listing(0).price]);
    }

    #[test]
    fn config_and_offline_snapshot_survive_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shop.db");
        let mut config = default_config(GAME);
        {
            let mut db = ShopDb::open(&path).unwrap();
            assert_eq!(db.load_config().unwrap(), None);
            db.save_config(&config).unwrap();
            config.account_name = ACCOUNT.into();
            config.sync_interval_secs = 600;
            db.save_config(&config).unwrap();
            poll(&mut db, 0, &[listing(0)]).unwrap();
        }
        let db = ShopDb::open(&path).unwrap();
        assert_eq!(db.load_config().unwrap(), Some(config.clone()));
        let cached = db
            .load_active_snapshot(GAME, LEAGUE, ACCOUNT, &config.decay_rules, at(72))
            .unwrap()
            .unwrap();
        assert!(cached.sync.offline);
        assert_eq!(cached.sync.last_success_at, Some(at(0)));
        assert_eq!(cached.items[0].suggestion.as_ref().unwrap().amount, 14.0);
        assert_eq!(history(&db), [listing(0).price]);
    }
}
