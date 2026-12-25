//! Small aggregate diagnostics. Never return message bodies, customer details or credentials.
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub jobs_failed: i64,
    pub jobs_oldest_secs: f64,
    pub outbox_pending: i64,
    pub outbox_oldest_secs: f64,
    pub replies_failed: i64,
    pub replies_unknown: i64,
    pub replies_oldest_secs: f64,
    pub review_pending: i64,
    pub pages_unhealthy: i64,
}

impl Snapshot {
    pub fn alerts(&self) -> Vec<&'static str> {
        let mut alerts = Vec::new();
        for (bad, code) in [
            (self.jobs_failed > 0, "jobs_failed"),
            (self.jobs_oldest_secs > 120.0, "jobs_stalled"),
            (self.outbox_oldest_secs > 60.0, "outbox_stalled"),
            (self.replies_failed > 0, "replies_failed"),
            (self.replies_unknown > 0, "replies_unknown"),
            (self.replies_oldest_secs > 300.0, "replies_stalled"),
            (self.review_pending > 0, "shop_review_pending"),
            (self.pages_unhealthy > 0, "pages_unhealthy"),
        ] {
            if bad {
                alerts.push(code);
            }
        }
        alerts
    }
}

pub async fn snapshot(pool: &PgPool) -> Result<Snapshot, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET LOCAL statement_timeout = '5s'")
        .execute(&mut *tx)
        .await?;
    let value: serde_json::Value = sqlx::query_scalar(
        "SELECT jsonb_build_object(
          'jobsFailed', (SELECT count(*) FROM apalis.jobs WHERE status = 'Failed' AND attempts >= max_attempts),
          'jobsOldestSecs', (SELECT COALESCE(GREATEST(extract(epoch FROM now() - min(run_at)), 0), 0)
                            FROM apalis.jobs WHERE status IN ('Pending','Queued','Running') OR (status = 'Failed' AND attempts < max_attempts)),
          'outboxPending', (SELECT count(*) FROM outbox_events WHERE published_at IS NULL),
          'outboxOldestSecs', (SELECT COALESCE(extract(epoch FROM now() - min(created_at)), 0) FROM outbox_events WHERE published_at IS NULL),
          'repliesFailed', (SELECT count(*) FROM messages WHERE delivery_status = 'failed' AND NOT delivery_dismissed),
          'repliesUnknown', (SELECT count(*) FROM messages WHERE delivery_status = 'unknown' AND NOT delivery_dismissed),
          'repliesOldestSecs', (SELECT COALESCE(extract(epoch FROM now() - min(received_at)), 0) FROM messages WHERE delivery_status = 'sending'),
          'reviewPending', (SELECT count(*) FROM shop_message_review WHERE resolved_at IS NULL),
          'pagesUnhealthy', (SELECT count(*) FROM pages WHERE source = 'connected' AND status <> 'disconnected'
                            AND (status <> 'active' OR credentials_expires_at <= now())))",
    ).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    serde_json::from_value(value).map_err(|e| sqlx::Error::Decode(Box::new(e)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backlog_without_delay_is_not_an_incident_but_ambiguity_is() {
        let mut s = Snapshot {
            outbox_pending: 100,
            ..Default::default()
        };
        assert!(s.alerts().is_empty());
        s.outbox_oldest_secs = 61.0;
        s.review_pending = 1;
        assert_eq!(s.alerts(), ["outbox_stalled", "shop_review_pending"]);
        s.outbox_oldest_secs = 0.0;
        s.review_pending = 0;
        assert!(s.alerts().is_empty());
    }
}
