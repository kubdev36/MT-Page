//! Needs `docker compose up -d --wait`, then `cargo test -p database -- --include-ignored`.

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn migrations_create_business_tables_and_are_idempotent() {
    let pool = database::testing::pool().await.expect("test database");

    database::run_migrations(&pool).await.expect("first run");
    database::run_migrations(&pool)
        .await
        .expect("second run must be a no-op");

    for table in [
        "customers",
        "conversations",
        "messages",
        "outbox_events",
        "read_receipts",
    ] {
        assert!(
            database::table_exists(&pool, &format!("public.{table}"))
                .await
                .expect("query"),
            "table {table} missing"
        );
    }
    database::ping(&pool, std::time::Duration::from_secs(1))
        .await
        .expect("ping");
}
