//! Read-only official trade search and listing retrieval.

mod client;
mod models;
mod rate_limit;

pub use client::{TradeClient, TradeError};
pub use models::{NormalizedTradeListing, TradeSyncResult};
pub use rate_limit::{Endpoint, RateLimiter};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::GameId;
    use serde_json::{Value, json};
    use std::time::{Duration, Instant};
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::TcpListener,
    };

    const OK: &str = "200 OK";

    async fn mock(
        game: GameId,
        count: usize,
        mut reply: impl FnMut(usize, &str, Value) -> (&'static str, Value),
    ) -> Result<TradeSyncResult, TradeError> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client =
            TradeClient::with_base_url(&format!("http://{}", listener.local_addr().unwrap()))
                .unwrap();
        let server = async {
            for i in 0..count {
                let (stream, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(stream);
                let mut request = String::new();
                reader.read_line(&mut request).await.unwrap();
                let mut length = 0;
                let mut agent = false;
                loop {
                    let mut line = String::new();
                    assert!(reader.read_line(&mut line).await.unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    let lower = line.trim().to_ascii_lowercase();
                    assert!(!lower.starts_with("cookie:") && !lower.starts_with("authorization:"));
                    agent |= lower == "user-agent: ange-shop-overlay/0.1.0";
                    if let Some(v) = lower.strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap();
                    }
                }
                assert!(agent);
                let mut bytes = vec![0; length];
                reader.read_exact(&mut bytes).await.unwrap();
                let body = if length == 0 {
                    Value::Null
                } else {
                    serde_json::from_slice(&bytes).unwrap()
                };
                let (status, response) = reply(
                    i,
                    request.trim_end().strip_suffix(" HTTP/1.1").unwrap(),
                    body,
                );
                let body = response.to_string();
                let data = format!(
                    "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                reader.get_mut().write_all(data.as_bytes()).await.unwrap();
            }
            drop(listener);
        };
        tokio::time::timeout(Duration::from_secs(10), async {
            let (result, ()) = tokio::join!(client.sync(game, "New League", "Trader#1234"), server);
            result
        })
        .await
        .expect("mock request count or rate limit mismatch")
    }

    fn search(ids: impl Iterator<Item = usize>, total: usize, query: &str) -> Value {
        json!({"id": query, "total": total, "result": ids.map(|id| id.to_string()).collect::<Vec<_>>()})
    }

    fn row(n: usize) -> Value {
        json!({
            "id": n.to_string(),
            "item": {"id": format!("item{n}"), "typeLine": "Boots", "w": 2, "h": 2, "stackSize": 5},
            "listing": {
                "indexed": "2026-12-19T11:12:13Z",
                "stash": {"name": "Ange", "x": 2, "y": 0},
                "price": {"amount": n, "currency": "chaos"}
            }
        })
    }

    fn fetch(path: &str, query: &str, expected: usize) -> Value {
        let part = path
            .strip_prefix("GET /api/trade2/fetch/")
            .unwrap()
            .strip_suffix(&format!("?query={query}&realm=poe2"))
            .unwrap();
        let rows: Vec<_> = part.split(',').map(|s| row(s.parse().unwrap())).collect();
        assert_eq!(rows.len(), expected);
        json!({"result": rows})
    }

    #[tokio::test]
    async fn chunks_23_with_query_and_realm() {
        let result = mock(GameId::Poe2, 4, |i, path, body| {
            if i == 0 {
                assert_eq!(path, "POST /api/trade2/search/poe2/New%20League");
                assert_eq!(body["query"]["status"]["option"], "securable");
                assert_eq!(
                    body["query"]["filters"]["trade_filters"]["filters"]["account"]["input"],
                    "Trader#1234"
                );
                (OK, search(1..=23, 23, "abc"))
            } else {
                (OK, fetch(path, "abc", if i == 3 { 3 } else { 10 }))
            }
        })
        .await
        .unwrap();
        assert_eq!(result.listings.len(), 23);
        assert!(!result.truncated);
        let last = &result.listings[22];
        assert_eq!(last.item_id, "item23");
        assert_eq!(
            (last.x, last.y, last.width, last.height, last.stack_size),
            (2, 0, 2, 2, 5)
        );
        assert_eq!(
            last.indexed_at.unwrap().to_rfc3339(),
            "2026-12-19T11:12:13+00:00"
        );
        assert_eq!(
            serde_json::from_str::<Value>(&last.raw_json).unwrap(),
            row(23)
        );
    }

    #[tokio::test]
    async fn retry_after_delays_retry_and_poe1_omits_realm() {
        let mut first = Instant::now();
        let result = mock(GameId::Poe1, 3, |i, path, _| {
            if i == 2 {
                assert_eq!(path, "GET /api/trade/fetch/1,2,3?query=abc");
                let mut unpriced = row(2);
                unpriced["listing"]["price"] = Value::Null;
                return (
                    "200 OK\r\nX-Rate-Limit-Ip: 1:10:60\r\nX-Rate-Limit-Ip-State: 1:10:0",
                    json!({"result": [null, row(1), unpriced, row(1)]}),
                );
            }
            assert_eq!(path, "POST /api/trade/search/New%20League");
            if i == 0 {
                first = Instant::now();
                ("429 Too Many Requests\r\nRetry-After: 1", Value::Null)
            } else {
                assert!(first.elapsed() >= Duration::from_secs(1));
                (OK, search(1..=3, 3, "abc"))
            }
        })
        .await
        .unwrap();
        assert_eq!(result.listings.len(), 1);
        assert!(result.truncated);
        assert!(result.next_allowed_at.is_some());
    }

    #[tokio::test]
    async fn price_shard_overlaps_both_ends_without_duplicate_fetches() {
        let result = mock(GameId::Poe2, 26, |i, path, body| {
            let response = match i {
                0 => {
                    assert_eq!(body["sort"], json!({"price": "asc"}));
                    search(1..=100, 230, "low")
                }
                1..=10 => fetch(path, "low", 10),
                11 => {
                    assert_eq!(body["sort"], json!({"price": "desc"}));
                    search((131..=230).rev(), 230, "high")
                }
                12..=21 => fetch(path, "high", 10),
                22 => {
                    assert_eq!(
                        body["query"]["filters"]["trade_filters"]["filters"]["price"],
                        json!({"option":"chaos", "min":100.0})
                    );
                    search(100..=199, 131, "middle")
                }
                _ => fetch(path, "middle", 10),
            };
            (OK, response)
        })
        .await
        .unwrap();
        assert!(!result.truncated);
        assert_eq!(result.total_reported, 230);
        let mut ids: Vec<_> = result
            .listings
            .iter()
            .map(|r| r.listing_id.parse::<usize>().unwrap())
            .collect();
        ids.sort_unstable();
        assert_eq!(ids, (1..=230).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn stops_after_a_second_429() {
        let result = mock(GameId::Poe2, 2, |_, _, _| {
            ("429 Too Many Requests\r\nRetry-After: 0", Value::Null)
        })
        .await;
        assert!(matches!(result, Err(TradeError::RateLimited)));
    }

    #[tokio::test]
    async fn caps_continuously_advancing_pages_at_64_requests() {
        let result = mock(GameId::Poe2, 64, |i, path, _| {
            if i % 11 == 0 {
                let start = 100 * (i / 11);
                (OK, search(start + 1..=start + 100, 10_000, "more"))
            } else {
                (OK, fetch(path, "more", 10))
            }
        })
        .await
        .unwrap();
        assert!(result.truncated);
        assert_eq!(result.listings.len(), 580);
    }

    #[tokio::test]
    async fn repeated_page_terminates_with_truncation() {
        let result = mock(GameId::Poe2, 6, |i, path, _| {
            if i == 1 {
                (OK, fetch(path, "same", 1))
            } else {
                (OK, search(1..=1, 101, "same"))
            }
        })
        .await
        .unwrap();
        assert!(result.truncated);
        assert_eq!(result.listings.len(), 1);
    }
}
