//! Sliding windows for GGG's IP and account rules, keyed by endpoint and period.

use chrono::{DateTime, TimeDelta, Utc};
use reqwest::{StatusCode, header::HeaderMap};
use std::{
    collections::{HashMap, VecDeque},
    time::Duration,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Endpoint {
    Search,
    Fetch,
}

#[derive(Debug, Default)]
pub struct RateLimiter {
    endpoints: HashMap<Endpoint, Limits>,
}

#[derive(Debug, Default)]
struct Limits {
    ip: HashMap<u32, Window>,
    account: HashMap<u32, Window>,
    blocked_until: Option<DateTime<Utc>>,
}

#[derive(Debug, Default)]
struct Window {
    limit: u32,
    penalty: u32,
    // Counts avoid allocating one entry per hit reported by other clients.
    hits: VecDeque<(DateTime<Utc>, u32)>,
}

fn seconds(n: u32) -> TimeDelta {
    TimeDelta::seconds(n.into())
}

impl Window {
    fn record(&mut self, now: DateTime<Utc>, period: u32, reported: Option<u32>) {
        while self
            .hits
            .front()
            .is_some_and(|(time, _)| *time + seconds(period) <= now)
        {
            self.hits.pop_front();
        }
        self.hits.push_back((now, 1));
        let Some(count) = reported else { return };
        let known: u64 = self.hits.iter().map(|&(_, n)| u64::from(n)).sum();
        if known < u64::from(count) {
            // The ages of external hits are unknown. Assume they happened now.
            self.hits.push_back((now, count - known as u32));
        } else {
            let mut expired = known - u64::from(count);
            while expired > 0 {
                let Some((_, n)) = self.hits.front_mut() else {
                    break;
                };
                if expired < u64::from(*n) {
                    *n -= expired as u32;
                    break;
                }
                expired -= u64::from(*n);
                self.hits.pop_front();
            }
        }
    }

    fn deadline(&self, period: u32) -> Option<DateTime<Utc>> {
        // Enough hits must expire to put the next request within the limit.
        let mut remaining = self.limit;
        for &(time, count) in self.hits.iter().rev() {
            if count >= remaining {
                return Some(time + seconds(period));
            }
            remaining -= count;
        }
        None
    }
}

fn triples<'a>(headers: &'a HeaderMap, key: &str) -> impl Iterator<Item = (u32, u32, u32)> + 'a {
    headers
        .get_all(key)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|line| line.split(','))
        .filter_map(|rule| {
            let mut fields = rule.split(':').map(|n| n.trim().parse::<u32>().ok());
            let triple = (fields.next()??, fields.next()??, fields.next()??);
            (fields.next().is_none() && triple.1 > 0).then_some(triple)
        })
}

fn update_windows(
    windows: &mut HashMap<u32, Window>,
    headers: &HeaderMap,
    key: &str,
    now: DateTime<Utc>,
) -> u32 {
    let rules: Vec<_> = triples(headers, key).filter(|r| r.0 > 0).collect();
    if !rules.is_empty() {
        windows.retain(|period, _| rules.iter().any(|r| r.1 == *period));
        for (limit, period, penalty) in rules {
            let window = windows.entry(period).or_default();
            window.limit = limit;
            window.penalty = penalty;
        }
    }
    let states: HashMap<_, _> = triples(headers, &format!("{key}-state"))
        .map(|(hits, period, active)| (period, (hits, active)))
        .collect();
    let mut timeout = states
        .values()
        .map(|&(_, active)| active)
        .max()
        .unwrap_or(0);
    for (&period, window) in windows {
        let state = states.get(&period).copied();
        window.record(now, period, state.map(|(n, _)| n));
        if matches!(state, Some((hits, 0)) if hits > window.limit) {
            timeout = timeout.max(window.penalty);
        }
    }
    timeout
}

impl Limits {
    fn deadline(&self) -> Option<DateTime<Utc>> {
        self.ip
            .iter()
            .chain(&self.account)
            .filter_map(|(&period, window)| window.deadline(period))
            .chain(self.blocked_until)
            .max()
    }
}

impl RateLimiter {
    /// Record every HTTP response, including errors and responses without headers.
    pub fn observe(&mut self, endpoint: Endpoint, status: StatusCode, headers: &HeaderMap) {
        self.observe_at(endpoint, status, headers, Utc::now());
    }

    fn observe_at(
        &mut self,
        endpoint: Endpoint,
        status: StatusCode,
        headers: &HeaderMap,
        now: DateTime<Utc>,
    ) {
        let limits = self.endpoints.entry(endpoint).or_default();
        let ip = update_windows(&mut limits.ip, headers, "x-rate-limit-ip", now);
        let account = update_windows(&mut limits.account, headers, "x-rate-limit-account", now);
        let mut timeout = ip.max(account);
        if status == StatusCode::TOO_MANY_REQUESTS {
            let retry = headers
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u32>().ok());
            timeout = timeout.max(retry.unwrap_or(if timeout == 0 { 60 } else { timeout }));
        }
        if timeout > 0 {
            limits.blocked_until = limits.blocked_until.max(Some(now + seconds(timeout)));
        }
    }

    pub fn wait_duration(&self, endpoint: Endpoint) -> Duration {
        self.endpoints
            .get(&endpoint)
            .and_then(Limits::deadline)
            .and_then(|t| (t - Utc::now()).to_std().ok())
            .unwrap_or_default()
    }

    /// Latest outstanding deadline across both endpoints for the sync scheduler.
    pub fn next_allowed_at(&self) -> Option<DateTime<Utc>> {
        self.endpoints
            .values()
            .filter_map(Limits::deadline)
            .max()
            .filter(|t| *t > Utc::now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Endpoint::*;

    #[test]
    fn windows_slide_independently_and_reconcile_external_hits() {
        let now = Utc::now();
        let mut limiter = RateLimiter::default();
        let mut h = HeaderMap::new();
        h.insert("X-Rate-Limit-Ip", "2:10:30, bad, 5:60:90".parse().unwrap());
        h.insert("X-Rate-Limit-Ip-State", "3:60:0,1:10:0".parse().unwrap());
        h.insert("X-Rate-Limit-Account", "3:20:45".parse().unwrap());
        h.insert("X-Rate-Limit-Account-State", "1:20:0".parse().unwrap());
        limiter.observe_at(Search, StatusCode::OK, &h, now);
        assert_eq!(limiter.next_allowed_at(), None);
        h.insert("X-Rate-Limit-Ip-State", "2:10:0,4:60:0".parse().unwrap());
        h.insert("X-Rate-Limit-Account-State", "2:20:0".parse().unwrap());
        limiter.observe_at(Search, StatusCode::OK, &h, now + seconds(3));
        assert_eq!(limiter.next_allowed_at(), Some(now + seconds(10)));
        assert_eq!(limiter.wait_duration(Fetch), Duration::ZERO);
        limiter.observe_at(Search, StatusCode::OK, &HeaderMap::new(), now + seconds(10));
        assert_eq!(limiter.next_allowed_at(), Some(now + seconds(60)));
        h.insert("X-Rate-Limit-Ip", "20:10:10".parse().unwrap());
        h.insert("X-Rate-Limit-Account-State", "3:20:0".parse().unwrap());
        limiter.observe_at(Search, StatusCode::OK, &h, now + seconds(60));
        assert_eq!(limiter.next_allowed_at(), Some(now + seconds(80)));
    }

    #[test]
    fn backoff_takes_longest_active_restriction_or_retry_after() {
        let now = Utc::now();
        for (retry, expected) in [(5, 12), (18, 18)] {
            let mut h = HeaderMap::new();
            h.insert("Retry-After", retry.to_string().parse().unwrap());
            h.insert("X-Rate-Limit-Ip-State", "2:5:3,4:10:7".parse().unwrap());
            h.insert("X-Rate-Limit-Account-State", "3:5:12".parse().unwrap());
            let mut limiter = RateLimiter::default();
            limiter.observe_at(Fetch, StatusCode::TOO_MANY_REQUESTS, &h, now);
            assert_eq!(limiter.next_allowed_at(), Some(now + seconds(expected)));
            assert_eq!(limiter.wait_duration(Search), Duration::ZERO);
        }
    }
}
