use super::{DisappearedItem, IncomingListing, ReconcileReport, Result, StorageError};
use crate::{
    game::adapter_for,
    models::{
        AppConfig, DecayRule, GameId, PricePoint, ShopItem, ShopSnapshot, SyncStatus, TabLayout,
    },
    pricing::apply_pricing,
};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params, types::Type};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};

const SCHEMA_V1: &str = "
CREATE TABLE config (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    settings TEXT NOT NULL
);
CREATE TABLE shops (
    id INTEGER PRIMARY KEY,
    game TEXT NOT NULL,
    league TEXT NOT NULL,
    account_name TEXT NOT NULL,
    captured_at TEXT NOT NULL,
    UNIQUE (game, league, account_name)
);
CREATE TABLE listings (
    shop_id INTEGER NOT NULL REFERENCES shops(id),
    item_id TEXT NOT NULL,
    listing_id TEXT NOT NULL,
    tab_name TEXT NOT NULL,
    x INTEGER NOT NULL, y INTEGER NOT NULL,
    width INTEGER NOT NULL, height INTEGER NOT NULL,
    name TEXT NOT NULL, type_line TEXT NOT NULL, icon_url TEXT,
    stack_size INTEGER NOT NULL,
    price_amount REAL NOT NULL CHECK (price_amount > 0),
    price_currency TEXT NOT NULL,
    observed_at TEXT NOT NULL,
    indexed_at TEXT, raw_json TEXT NOT NULL,
    first_seen_at TEXT NOT NULL, last_seen_at TEXT NOT NULL,
    last_price_change_at TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('active', 'disappeared')),
    disappeared_at TEXT,
    PRIMARY KEY (shop_id, item_id),
    CHECK ((status = 'active') = (disappeared_at IS NULL))
);
CREATE INDEX by_status ON listings(shop_id, status);
CREATE TABLE price_history (
    id INTEGER PRIMARY KEY,
    shop_id INTEGER NOT NULL,
    item_id TEXT NOT NULL,
    price_amount REAL NOT NULL,
    price_currency TEXT NOT NULL,
    observed_at TEXT NOT NULL,
    FOREIGN KEY (shop_id, item_id) REFERENCES listings(shop_id, item_id)
);
CREATE INDEX by_item ON price_history(shop_id, item_id, id);
PRAGMA user_version = 1;
";

pub struct ShopDb {
    conn: Connection,
}

fn game_key(game: GameId) -> &'static str {
    match game {
        GameId::Poe1 => "poe1",
        GameId::Poe2 => "poe2",
    }
}

// Fixed precision UTC strings sort chronologically, including subsecond polls.
fn stamp(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Nanos, true)
}

fn time(row: &Row<'_>, column: &str) -> rusqlite::Result<DateTime<Utc>> {
    let index = row.as_ref().column_index(column)?;
    row.get::<_, String>(index)?
        .parse()
        .map_err(|err| rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(err)))
}

fn price(row: &Row<'_>) -> rusqlite::Result<PricePoint> {
    Ok(PricePoint {
        amount: row.get("price_amount")?,
        currency: row.get("price_currency")?,
        observed_at: time(row, "observed_at")?,
    })
}

impl ShopDb {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::initialize(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::initialize(Connection::open_in_memory()?)
    }

    fn initialize(mut conn: Connection) -> Result<Self> {
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        match tx.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))? {
            0 => tx.execute_batch(SCHEMA_V1)?,
            1 => (),
            version => return Err(StorageError::UnsupportedVersion(version)),
        }
        tx.commit()?;
        Ok(Self { conn })
    }

    pub fn save_config(&self, config: &AppConfig) -> Result<()> {
        let settings = serde_json::to_string(config)?;
        // Non-finite floats serialize to null. Never overwrite a readable config with one.
        serde_json::from_str::<AppConfig>(&settings)?;
        self.conn.execute(
            "INSERT INTO config VALUES (1, ?1) ON CONFLICT(id) DO UPDATE SET settings = excluded.settings",
            [settings],
        )?;
        Ok(())
    }

    pub fn load_config(&self) -> Result<Option<AppConfig>> {
        let json: Option<String> = self
            .conn
            .query_row("SELECT settings FROM config WHERE id = 1", [], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(json.map(|s| serde_json::from_str(&s)).transpose()?)
    }

    /// Call only for complete successful polls. An empty poll clears the active shop.
    pub fn reconcile_snapshot(
        &mut self,
        game: GameId,
        league: &str,
        account_name: &str,
        captured_at: DateTime<Utc>,
        listings: &[IncomingListing],
        rules: &[DecayRule],
    ) -> Result<ReconcileReport> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let captured = stamp(captured_at);
        let shop_id: i64 = tx.query_row(
            "INSERT INTO shops (game, league, account_name, captured_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(game, league, account_name) DO UPDATE SET captured_at = excluded.captured_at
             WHERE excluded.captured_at >= shops.captured_at RETURNING id",
            params![game_key(game), league, account_name, captured], |row| row.get(0),
        ).optional()?.ok_or(StorageError::OlderSnapshot)?;

        let mut ids = HashSet::with_capacity(listings.len());
        let (mut inserted, mut repriced, mut relisted) = (0, 0, 0);
        for item in listings {
            if item.item_id.trim().is_empty()
                || !ids.insert(&item.item_id)
                || !item.price.amount.is_finite()
                || item.price.amount <= 0.0
                || item.price.currency.trim().is_empty()
            {
                return Err(StorageError::InvalidListing(item.item_id.clone()));
            }
            let previous = tx
                .prepare_cached(
                    "SELECT price_amount, price_currency, status = 'disappeared'
                     FROM listings WHERE shop_id = ?1 AND item_id = ?2",
                )?
                .query_row(params![shop_id, item.item_id], |row| {
                    Ok((
                        row.get::<_, f64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, bool>(2)?,
                    ))
                })
                .optional()?;
            let changed = match previous {
                None => {
                    inserted += 1;
                    true
                }
                Some((amount, currency, absent)) => {
                    relisted += usize::from(absent);
                    let different = (amount - item.price.amount).abs() > 1e-6
                        || currency != item.price.currency;
                    repriced += usize::from(different);
                    different
                }
            };
            store_listing(&tx, shop_id, item, &captured, changed)?;
        }

        // The bundled SQLite supports json_each. One parameter handles any shop size,
        // including an empty set and repeated captures at the same timestamp.
        let disappeared = tx.execute(
            "UPDATE listings SET status = 'disappeared', disappeared_at = ?2
             WHERE shop_id = ?1 AND status = 'active'
             AND item_id NOT IN (SELECT value FROM json_each(?3))",
            params![shop_id, captured, serde_json::to_string(&ids)?],
        )?;
        let snapshot = read_snapshot(&tx, game, league, account_name, rules, captured_at, false)?
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        tx.commit()?;
        Ok(ReconcileReport {
            snapshot,
            inserted,
            repriced,
            relisted,
            disappeared,
        })
    }

    /// Load the offline view, refreshing suggestions at now without changing ledger times.
    pub fn load_active_snapshot(
        &self,
        game: GameId,
        league: &str,
        account_name: &str,
        rules: &[DecayRule],
        now: DateTime<Utc>,
    ) -> Result<Option<ShopSnapshot>> {
        let tx = self.conn.unchecked_transaction()?;
        let snapshot = read_snapshot(&tx, game, league, account_name, rules, now, true)?;
        tx.commit()?;
        Ok(snapshot)
    }

    pub fn load_price_history(
        &self,
        game: GameId,
        league: &str,
        account_name: &str,
        item_id: &str,
    ) -> Result<Vec<PricePoint>> {
        let mut stmt = self.conn.prepare(
            "SELECT price_amount, price_currency, observed_at FROM price_history h
             JOIN shops s ON s.id = h.shop_id
             WHERE game = ?1 AND league = ?2 AND account_name = ?3 AND item_id = ?4 ORDER BY h.id",
        )?;
        Ok(stmt
            .query_map(
                params![game_key(game), league, account_name, item_id],
                price,
            )?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn load_disappeared_items(
        &self,
        game: GameId,
        league: &str,
        account_name: &str,
    ) -> Result<Vec<DisappearedItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT item_id, tab_name, x, y, price_amount, price_currency, observed_at,
                    last_seen_at, disappeared_at FROM listings l JOIN shops s ON s.id = l.shop_id
             WHERE game = ?1 AND league = ?2 AND account_name = ?3 AND status = 'disappeared'
             ORDER BY disappeared_at DESC, item_id",
        )?;
        Ok(stmt
            .query_map(params![game_key(game), league, account_name], |row| {
                Ok(DisappearedItem {
                    item_id: row.get("item_id")?,
                    tab_name: row.get("tab_name")?,
                    x: row.get("x")?,
                    y: row.get("y")?,
                    price: price(row)?,
                    last_seen_at: time(row, "last_seen_at")?,
                    disappeared_at: time(row, "disappeared_at")?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
}

fn store_listing(
    conn: &Connection,
    shop_id: i64,
    item: &IncomingListing,
    captured: &str,
    changed: bool,
) -> Result<()> {
    let observed = stamp(item.price.observed_at);
    // Keep the previous amount for sub-epsilon noise so cumulative drift is measured
    // against the last recorded price. Moves and relistings only update metadata.
    conn.prepare_cached(
        "INSERT INTO listings (
            shop_id, item_id, listing_id, tab_name, x, y, width, height, name, type_line,
            icon_url, stack_size, price_amount, price_currency, observed_at, indexed_at,
            raw_json, first_seen_at, last_seen_at, last_price_change_at, status
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                   ?17, ?18, ?18, ?18, 'active')
         ON CONFLICT(shop_id, item_id) DO UPDATE SET
            listing_id = excluded.listing_id, tab_name = excluded.tab_name,
            x = excluded.x, y = excluded.y, width = excluded.width, height = excluded.height,
            name = excluded.name, type_line = excluded.type_line, icon_url = excluded.icon_url,
            stack_size = excluded.stack_size, indexed_at = excluded.indexed_at,
            raw_json = excluded.raw_json, last_seen_at = excluded.last_seen_at,
            status = 'active', disappeared_at = NULL, observed_at = excluded.observed_at,
            price_currency = excluded.price_currency,
            price_amount = CASE WHEN ?19 THEN excluded.price_amount ELSE price_amount END,
            last_price_change_at = CASE WHEN ?19 THEN excluded.last_seen_at ELSE last_price_change_at END",
    )?.execute(params![
        shop_id, item.item_id, item.listing_id, item.tab_name, item.x, item.y,
        item.width, item.height, item.name, item.type_line, item.icon_url,
        item.stack_size, item.price.amount, item.price.currency, observed,
        item.indexed_at.map(stamp), item.raw_json, captured, changed,
    ])?;
    if changed {
        conn.prepare_cached(
            "INSERT INTO price_history (shop_id, item_id, price_amount, price_currency, observed_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?.execute(params![shop_id, item.item_id, item.price.amount, item.price.currency, observed])?;
    }
    Ok(())
}

fn read_snapshot(
    conn: &Connection,
    game: GameId,
    league: &str,
    account_name: &str,
    rules: &[DecayRule],
    now: DateTime<Utc>,
    offline: bool,
) -> Result<Option<ShopSnapshot>> {
    let shop = conn.query_row(
        "SELECT id, captured_at FROM shops WHERE game = ?1 AND league = ?2 AND account_name = ?3",
        params![game_key(game), league, account_name],
        |row| Ok((row.get::<_, i64>(0)?, time(row, "captured_at")?)),
    ).optional()?;
    let Some((id, captured_at)) = shop else {
        return Ok(None);
    };

    let mut stmt = conn.prepare(
        "SELECT item_id, listing_id, tab_name, x, y, width, height, name, type_line, icon_url,
                stack_size, price_amount, price_currency, observed_at, indexed_at,
                first_seen_at, last_seen_at, last_price_change_at
         FROM listings WHERE shop_id = ?1 AND status = 'active' ORDER BY tab_name, y, x, item_id",
    )?;
    let mut rows = stmt.query([id])?;
    let mut items = Vec::new();
    let mut tabs = BTreeMap::new();
    let sizes = adapter_for(game).grid_sizes();
    while let Some(row) = rows.next()? {
        let mut item = ShopItem {
            item_id: row.get("item_id")?,
            listing_id: row.get("listing_id")?,
            tab_name: row.get("tab_name")?,
            x: row.get("x")?,
            y: row.get("y")?,
            width: row.get("width")?,
            height: row.get("height")?,
            name: row.get("name")?,
            type_line: row.get("type_line")?,
            icon_url: row.get("icon_url")?,
            stack_size: row.get("stack_size")?,
            price: price(row)?,
            indexed_at: if row.get_ref("indexed_at")?.data_type() == Type::Null {
                None
            } else {
                Some(time(row, "indexed_at")?)
            },
            first_seen_at: time(row, "first_seen_at")?,
            last_seen_at: time(row, "last_seen_at")?,
            last_price_change_at: time(row, "last_price_change_at")?,
            suggestion: None,
        };
        apply_pricing(&mut item, rules, now);
        let layout = tabs
            .entry(item.tab_name.clone())
            .or_insert_with(|| TabLayout {
                name: item.tab_name.clone(),
                columns: sizes[0].0,
                rows: sizes[0].1,
            });
        let right = item.x.saturating_add(item.width);
        let bottom = item.y.saturating_add(item.height);
        if (right > layout.columns || bottom > layout.rows)
            && let Some(&(columns, rows)) = sizes.iter().find(|&&(w, h)| w >= right && h >= bottom)
        {
            layout.columns = columns;
            layout.rows = rows;
        }
        items.push(item);
    }

    Ok(Some(ShopSnapshot {
        game,
        league: league.into(),
        account_name: account_name.into(),
        captured_at,
        tabs: tabs.into_values().collect(),
        items,
        sync: SyncStatus {
            in_progress: false,
            last_success_at: Some(captured_at),
            next_attempt_at: None,
            last_error: None,
            offline,
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_database_enforces_pragmas_and_rejects_newer_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("version.db");
        {
            let db = ShopDb::open(&path).unwrap();
            let mode: String = db
                .conn
                .query_row("PRAGMA journal_mode", [], |r| r.get(0))
                .unwrap();
            assert_eq!(mode, "wal");
            for sql in ["PRAGMA foreign_keys", "PRAGMA user_version"] {
                assert_eq!(
                    db.conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap(),
                    1
                );
            }
            db.conn.execute_batch("PRAGMA user_version = 2").unwrap();
        }
        assert!(matches!(
            ShopDb::open(path),
            Err(StorageError::UnsupportedVersion(2))
        ));
    }
}
