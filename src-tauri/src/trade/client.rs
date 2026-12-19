use super::{
    Endpoint, NormalizedTradeListing, RateLimiter, TradeSyncResult,
    models::{FetchResponse, SearchResponse, search_payload},
};
use crate::{
    game::{GameAdapter, adapter_for},
    models::GameId,
};
use chrono::{DateTime, Utc};
use reqwest::{Client, StatusCode, Url};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
    time::Duration,
};
use tokio::sync::Mutex;

const MAX_REQUESTS: usize = 64;
const FETCH_BATCH: usize = 10;

#[derive(Debug, thiserror::Error)]
pub enum TradeError {
    #[error("Trade request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Unexpected trade response status: {0}")]
    Status(StatusCode),
    #[error("Trade rate limit exceeded after retry")]
    RateLimited,
    #[error("Invalid trade search or listing ID")]
    InvalidId,
    #[error("A league and public account name are required")]
    MissingFilter,
    #[error("Trade base URL must be an HTTP(S) origin without credentials")]
    InvalidBaseUrl,
}

/// Reuse the client across syncs. Clones share both the connection pool and limiter.
#[derive(Clone)]
pub struct TradeClient {
    http: Client,
    base: Option<Url>,
    limiter: Arc<Mutex<RateLimiter>>,
}

impl TradeClient {
    pub fn new() -> Result<Self, TradeError> {
        let http = Client::builder()
            .user_agent("ange-shop-overlay/0.1.0")
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self {
            http,
            base: None,
            limiter: Arc::default(),
        })
    }

    /// Override only the origin, preserving adapter paths and query parameters.
    pub fn with_base_url(origin: &str) -> Result<Self, TradeError> {
        let url = Url::parse(origin).map_err(|_| TradeError::InvalidBaseUrl)?;
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(TradeError::InvalidBaseUrl);
        }
        Ok(Self {
            base: Some(url),
            ..Self::new()?
        })
    }

    pub async fn next_allowed_at(&self) -> Option<DateTime<Utc>> {
        self.limiter.lock().await.next_allowed_at()
    }

    pub async fn sync(
        &self,
        game: GameId,
        league: &str,
        account: &str,
    ) -> Result<TradeSyncResult, TradeError> {
        let (league, account) = (league.trim(), account.trim());
        if league.is_empty() || account.is_empty() {
            return Err(TradeError::MissingFilter);
        }
        let mut sync = SyncRun {
            client: self,
            adapter: adapter_for(game),
            league,
            account,
            remaining: MAX_REQUESTS,
            seen: HashSet::new(),
            listings: Vec::new(),
            total: 0,
            incomplete: false,
        };
        sync.collect().await?;
        Ok(TradeSyncResult {
            truncated: sync.incomplete || sync.seen.len() < sync.total as usize,
            total_reported: sync.total,
            listings: sync.listings,
            next_allowed_at: self.next_allowed_at().await,
        })
    }
}

struct SyncRun<'a> {
    client: &'a TradeClient,
    adapter: &'static dyn GameAdapter,
    league: &'a str,
    account: &'a str,
    remaining: usize,
    seen: HashSet<String>,
    listings: Vec<NormalizedTradeListing>,
    total: u32,
    incomplete: bool,
}

impl SyncRun<'_> {
    // None means the per-sync wire request budget was exhausted (including retries).
    async fn request<T: DeserializeOwned>(
        &mut self,
        mut url: Url,
        body: Option<Value>,
    ) -> Result<Option<T>, TradeError> {
        if let Some(base) = &self.client.base {
            let mut target = base.clone();
            target.set_path(url.path());
            target.set_query(url.query());
            url = target;
        }
        let endpoint = if body.is_some() {
            Endpoint::Search
        } else {
            Endpoint::Fetch
        };
        for _ in 0..2 {
            if self.remaining == 0 {
                self.incomplete = true;
                return Ok(None);
            }
            self.remaining -= 1;
            // Serialize check through response headers so concurrent syncs can't
            // both spend the last slot. Release the lock during sleeps and decoding.
            let mut limiter = self.client.limiter.lock().await;
            loop {
                let wait = limiter.wait_duration(endpoint);
                if wait.is_zero() {
                    break;
                }
                drop(limiter);
                tokio::time::sleep(wait).await;
                limiter = self.client.limiter.lock().await;
            }
            let request = match &body {
                Some(data) => self.client.http.post(url.clone()).json(data),
                None => self.client.http.get(url.clone()),
            };
            let response = request.send().await?;
            let status = response.status();
            limiter.observe(endpoint, status, response.headers());
            drop(limiter);
            if status == StatusCode::TOO_MANY_REQUESTS {
                continue;
            }
            if !status.is_success() {
                return Err(TradeError::Status(status));
            }
            return Ok(Some(response.json().await?));
        }
        Err(TradeError::RateLimited)
    }

    fn needs_more(&self) -> bool {
        self.remaining > 0 && self.seen.len() < self.total as usize
    }

    async fn collect(&mut self) -> Result<(), TradeError> {
        self.page(json!({"price":"asc"}), None).await?;
        if !self.needs_more() {
            return Ok(());
        }

        // Search only returns the first 100 IDs. The opposite end covers
        // shops up to 200 when there are no ties at the boundary.
        let mut cursors = BTreeMap::new();
        for item in &self.listings {
            let amount = cursors.entry(item.price.currency.clone()).or_insert(0_f64);
            *amount = amount.max(item.price.amount);
        }
        self.page(json!({"price":"desc"}), None).await?;

        // Numeric amounts are comparable only within a currency. Use an
        // inclusive lower bound and deduplicate the overlapping boundary.
        for (currency, mut min) in cursors {
            while self.needs_more() {
                let start = self.listings.len();
                self.page(json!({"price":"asc"}), Some((&currency, min)))
                    .await?;
                let next = self.listings[start..]
                    .iter()
                    .filter(|item| item.price.currency == currency)
                    .map(|item| item.price.amount)
                    .fold(min, f64::max);
                if next <= min {
                    break;
                }
                min = next;
            }
        }
        // Ties or unseen currencies may still be reachable by listing time.
        for order in ["asc", "desc"] {
            if !self.needs_more() {
                break;
            }
            self.page(json!({"indexed":order}), None).await?;
        }
        Ok(())
    }

    async fn page(&mut self, sort: Value, cursor: Option<(&str, f64)>) -> Result<(), TradeError> {
        let body = search_payload(self.adapter, self.account, sort, cursor);
        let url = self.adapter.search_url(self.league);
        let Some(page) = self.request::<SearchResponse>(url, Some(body)).await? else {
            return Ok(());
        };
        if cursor.is_none() {
            self.total = self.total.max(page.total);
            self.incomplete |= page.inexact;
        }
        if page.id.trim().is_empty() {
            return Err(TradeError::InvalidId);
        }
        let mut ids = Vec::new();
        for id in &page.result {
            if id.is_empty()
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                return Err(TradeError::InvalidId);
            }
            if self.seen.insert(id.clone()) {
                ids.push(id.as_str());
            }
        }
        for batch in ids.chunks(FETCH_BATCH) {
            let mut url = self.adapter.fetch_url(batch);
            url.query_pairs_mut().append_pair("query", &page.id);
            if self.adapter.game_id() == GameId::Poe2 {
                url.query_pairs_mut().append_pair("realm", "poe2");
            }
            let Some(rows) = self.request::<FetchResponse>(url, None).await? else {
                break;
            };
            let now = Utc::now();
            let mut pending: HashSet<_> = batch.iter().copied().collect();
            for row in rows.result {
                match NormalizedTradeListing::parse(&row, now) {
                    Some(item) if pending.remove(item.listing_id.as_str()) => {
                        self.listings.push(item)
                    }
                    _ => tracing::warn!(
                        listing_id = row["id"].as_str(),
                        "Skipping incomplete, unpriced or unexpected trade listing"
                    ),
                }
            }
            self.incomplete |= !pending.is_empty();
        }
        Ok(())
    }
}
