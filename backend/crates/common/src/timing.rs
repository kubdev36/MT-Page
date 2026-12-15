//! Where a request spends its time: PostgreSQL and Redis, summed per request and logged with the `http`
//! line by the API middleware. Calls made outside a request (worker, spawned tasks) are not counted.

use std::{
    cell::Cell,
    future::Future,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Split {
    pg: Cell<Duration>,
    pg_calls: Cell<u32>,
    redis: Cell<Duration>,
    redis_calls: Cell<u32>,
}

tokio::task_local! {
    static SPLIT: Split;
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Totals {
    /// Includes waiting for a pool connection.
    pub pg_ms: f64,
    pub pg_calls: u32,
    pub redis_ms: f64,
    pub redis_calls: u32,
}

/// Runs `f` as one request and returns what it spent.
pub async fn measure<F: Future>(f: F) -> (F::Output, Totals) {
    SPLIT
        .scope(Split::default(), async {
            let out = f.await;
            let totals = SPLIT.with(|s| Totals {
                pg_ms: s.pg.get().as_secs_f64() * 1000.0,
                pg_calls: s.pg_calls.get(),
                redis_ms: s.redis.get().as_secs_f64() * 1000.0,
                redis_calls: s.redis_calls.get(),
            });
            (out, totals)
        })
        .await
}

pub async fn pg<F: Future>(f: F) -> F::Output {
    let started = Instant::now();
    let out = f.await;
    let _ = SPLIT.try_with(|s| {
        s.pg.set(s.pg.get() + started.elapsed());
        s.pg_calls.set(s.pg_calls.get() + 1);
    });
    out
}

pub async fn redis<F: Future>(f: F) -> F::Output {
    let started = Instant::now();
    let out = f.await;
    let _ = SPLIT.try_with(|s| {
        s.redis.set(s.redis.get() + started.elapsed());
        s.redis_calls.set(s.redis_calls.get() + 1);
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sums_calls_inside_a_request_only() {
        pg(tokio::time::sleep(Duration::from_millis(5))).await; // outside: ignored
        let ((), t) = measure(async {
            pg(tokio::time::sleep(Duration::from_millis(10))).await;
            pg(async {}).await;
            redis(tokio::time::sleep(Duration::from_millis(5))).await;
        })
        .await;
        assert_eq!((t.pg_calls, t.redis_calls), (2, 1));
        assert!(t.pg_ms >= 10.0 && t.redis_ms >= 5.0, "{t:?}");
    }
}
