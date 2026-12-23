use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    Json,
    extract::{ConnectInfo, Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde::Serialize;

const PRUNE_THRESHOLD: usize = 1024;
const MAX_BUCKETS: usize = 4096;

#[derive(Clone, Debug)]
pub struct RateLimiter {
    max_requests: usize,
    window: Duration,
    trust_proxy: bool,
    buckets: Arc<Mutex<HashMap<IpAddr, VecDeque<Instant>>>>,
}

#[derive(Serialize)]
struct RateLimitBody {
    error: String,
    retry_after_secs: u64,
}

impl RateLimiter {
    #[cfg(test)]
    pub fn new(max_requests: usize, window: Duration) -> Self {
        Self::with_proxy_trust(max_requests, window, false)
    }

    pub fn with_proxy_trust(max_requests: usize, window: Duration, trust_proxy: bool) -> Self {
        Self {
            max_requests: max_requests.max(1),
            window,
            trust_proxy,
            buckets: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn from_env() -> Self {
        let max_requests = std::env::var("RATE_LIMIT_MAX_REQUESTS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(20);

        let window_secs = std::env::var("RATE_LIMIT_WINDOW_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(60);

        let trust_proxy = matches!(
            std::env::var("TRUST_PROXY").ok().as_deref(),
            Some("1" | "true" | "TRUE" | "yes")
        );

        Self::with_proxy_trust(max_requests, Duration::from_secs(window_secs), trust_proxy)
    }

    pub fn max_requests(&self) -> usize {
        self.max_requests
    }

    pub fn window_secs(&self) -> u64 {
        self.window.as_secs()
    }

    /// True sliding-window check: eliminates 2× boundary bursts.
    /// Returns `Ok(())` when allowed, or `Err(retry_after_secs)` when limited.
    pub fn check(&self, ip: IpAddr, now: Instant) -> Result<(), u64> {
        let mut buckets = self.buckets.lock().unwrap_or_else(|e| e.into_inner());

        if buckets.len() >= PRUNE_THRESHOLD {
            buckets.retain(|_, hits| {
                while let Some(&front) = hits.front() {
                    if now.duration_since(front) >= self.window {
                        hits.pop_front();
                    } else {
                        break;
                    }
                }
                !hits.is_empty()
            });
        }

        // Hard cap prevents unbounded memory growth under spoofed-IP floods.
        if buckets.len() >= MAX_BUCKETS
            && !buckets.contains_key(&ip)
            && let Some(oldest_ip) = buckets
                .iter()
                .min_by_key(|(_, hits)| hits.back().copied())
                .map(|(k, _)| *k)
        {
            buckets.remove(&oldest_ip);
        }

        let hits = buckets.entry(ip).or_default();
        while let Some(&front) = hits.front() {
            if now.duration_since(front) >= self.window {
                hits.pop_front();
            } else {
                break;
            }
        }

        if hits.len() >= self.max_requests {
            let oldest = hits.front().copied().unwrap_or(now);
            let remaining = self.window.saturating_sub(now.duration_since(oldest));
            return Err(remaining.as_secs().max(1));
        }

        hits.push_back(now);
        Ok(())
    }
}

/// Only enable `TRUST_PROXY=true` behind a single reverse proxy that appends
/// the real client IP to the end of `X-Forwarded-For` (rightmost entry).
fn extract_client_ip(request: &Request, trust_proxy: bool) -> IpAddr {
    if trust_proxy
        && let Some(forwarded) = request
            .headers()
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.split(',').next_back())
            .and_then(|last| last.trim().parse::<IpAddr>().ok())
    {
        return forwarded;
    }

    request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
}

pub async fn rate_limit_middleware(
    State(limiter): State<RateLimiter>,
    request: Request,
    next: Next,
) -> Response {
    let ip = extract_client_ip(&request, limiter.trust_proxy);

    match limiter.check(ip, Instant::now()) {
        Ok(()) => next.run(request).await,
        Err(retry_after_secs) => {
            let body = RateLimitBody {
                error: format!("Rate limit exceeded. Try again in {retry_after_secs} second(s)."),
                retry_after_secs,
            };
            let mut resp = (StatusCode::TOO_MANY_REQUESTS, Json(body)).into_response();
            if let Ok(val) = HeaderValue::from_str(&retry_after_secs.to_string()) {
                resp.headers_mut().insert(header::RETRY_AFTER, val);
            }
            resp
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;

    #[test]
    fn sliding_window_blocks_boundary_bursts_and_isolates_ips() {
        let limiter = RateLimiter::new(2, Duration::from_secs(60));
        let ip_a: IpAddr = "127.0.0.1".parse().unwrap();
        let ip_b: IpAddr = "10.0.0.2".parse().unwrap();
        let t0 = Instant::now();

        assert!(limiter.check(ip_a, t0).is_ok());
        assert!(limiter.check(ip_a, t0 + Duration::from_secs(55)).is_ok());
        // Still within 60s of both hits -> rejected (no 2x boundary burst)
        assert_eq!(limiter.check(ip_a, t0 + Duration::from_secs(59)), Err(1));

        // Different IP gets its own fresh bucket
        assert!(limiter.check(ip_b, t0 + Duration::from_secs(59)).is_ok());

        // At t0 + 61s, the first hit expired while the second (t0+55) is still active
        assert!(limiter.check(ip_a, t0 + Duration::from_secs(61)).is_ok());
        assert!(limiter.check(ip_a, t0 + Duration::from_secs(62)).is_err());
    }

    #[test]
    fn trust_proxy_uses_rightmost_forwarded_ip() {
        let req = Request::builder()
            .uri("/api/parse")
            .header("x-forwarded-for", "1.1.1.1, 203.0.113.9")
            .body(Body::empty())
            .unwrap();

        assert_eq!(
            extract_client_ip(&req, true),
            "203.0.113.9".parse::<IpAddr>().unwrap()
        );
        assert_eq!(
            extract_client_ip(&req, false),
            IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        );
    }
}
