//! Worker side: publish serialized events to Redis. Connects lazily, reconnects after any error.

use std::time::Duration;

use contracts::REALTIME_CHANNEL;
use redis::aio::ConnectionManager;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

pub struct Publisher {
    client: redis::Client,
    conn: Option<ConnectionManager>,
}

impl Publisher {
    pub fn new(client: redis::Client) -> Self {
        Self { client, conn: None }
    }

    /// Make sure a connection exists (bounded by a timeout so a dead Redis fails fast).
    pub async fn connect(&mut self) -> Result<(), String> {
        if self.conn.is_some() {
            return Ok(());
        }
        match tokio::time::timeout(CONNECT_TIMEOUT, ConnectionManager::new(self.client.clone())).await {
            Ok(Ok(c)) => {
                self.conn = Some(c);
                Ok(())
            }
            Ok(Err(e)) => Err(format!("redis connect: {e}")),
            Err(_) => Err("redis connect timeout".to_string()),
        }
    }

    /// PUBLISH one JSON payload; returns how many subscribers (API processes) received it.
    pub async fn publish(&mut self, payload: &str) -> Result<i64, String> {
        self.connect().await?;
        let Some(conn) = self.conn.as_mut() else {
            return Err("no redis connection".to_string());
        };
        redis::cmd("PUBLISH")
            .arg(REALTIME_CHANNEL)
            .arg(payload)
            .query_async(conn)
            .await
            .map_err(|e| e.to_string())
    }

    /// Drop the connection so the next call reconnects.
    pub fn reset(&mut self) {
        self.conn = None;
    }
}
