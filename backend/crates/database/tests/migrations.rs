//! Needs `docker compose up -d --wait`, then `cargo test -p database -- --include-ignored`.

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn migrations_create_business_tables_and_are_idempotent() {
    let pool = database::testing::pool().await.expect("test database");

    database::run_migrations(&pool).await.expect("first run");
    database::run_migrations(&pool)
        .await
        .expect("second run must be a no-op");

    // Back on an older release: a migration it does not know (of the newer one) does not stop it.
    let newer = 99_991_231_000_001_i64;
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time)
         VALUES ($1, 'of a newer release', true, '\\x00', 0) ON CONFLICT DO NOTHING",
    )
    .bind(newer)
    .execute(&pool)
    .await
    .expect("a newer migration");
    let older_release = database::run_migrations(&pool).await;
    sqlx::query("DELETE FROM _sqlx_migrations WHERE version = $1")
        .bind(newer)
        .execute(&pool)
        .await
        .expect("clean up");
    older_release.expect("runs with a migration of a newer release in the database");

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
