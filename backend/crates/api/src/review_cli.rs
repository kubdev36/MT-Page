//! Operator-only CLI: does not expose message bodies on the public health endpoint.
use anyhow::{Result, bail};
use common::AppConfig;

pub async fn run(cfg: &AppConfig, args: &[String]) -> Result<()> {
    let pool = database::connect(cfg).await?;
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["list"] => {
            let rows: Vec<serde_json::Value> = sqlx::query_scalar(
                "SELECT jsonb_build_object('id', id, 'channel', channel_id, 'messageId', external_message_id,
                  'reason', reason, 'createdAt', created_at) FROM shop_message_review
                 WHERE resolved_at IS NULL ORDER BY id LIMIT 100",
            )
            .fetch_all(&pool)
            .await?;
            println!("{}", serde_json::to_string_pretty(&rows)?);
        }
        ["show", id] => {
            let row: Option<serde_json::Value> =
                sqlx::query_scalar("SELECT to_jsonb(r) FROM shop_message_review r WHERE id = $1")
                    .bind(id.parse::<i64>()?)
                    .fetch_optional(&pool)
                    .await?;
            println!("{}", serde_json::to_string_pretty(&row)?);
        }
        ["store", id, "--yes"] => {
            let resolved = database::shop_review::resolve(&pool, id.parse()?, true).await?;
            println!("resolved={resolved}");
        }
        ["retry"] => println!("resolved={}", database::shop_review::reconcile(&pool).await?),
        _ => bail!("Use: mtm-api review list | show ID | store ID --yes | retry"),
    }
    Ok(())
}
