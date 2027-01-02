//! Cài đặt > Chia hội thoại, saved by two people: the second one to save from the same page is refused instead of
//! putting back what the first changed. Needs `docker compose up -d --wait`, then
//! `cargo test -p database -- --include-ignored`. A file of its own: a save replaces every configuration, so it must
//! not run beside the tests of `assignment.rs`, which make their own (test binaries run one after another).

use database::assignment::{self, Save};
use sqlx::PgPool;

async fn pool() -> PgPool {
    database::testing::pool().await.expect("test database")
}

#[tokio::test]
#[ignore = "requires docker compose postgres on 127.0.0.1:55432"]
async fn a_save_from_a_page_opened_before_someone_elses_save_is_refused() {
    let pool = pool().await;
    let opened = assignment::setup(&pool).await.unwrap();
    let version = opened.version.expect("a version");
    let channels: Vec<String> = opened.configs.iter().flat_map(|c| c.channels.clone()).collect();

    // The first person saves: a new version.
    let mut first = opened.clone();
    first.settings.staff.limit = opened.settings.staff.limit % 1000 + 1;
    assert_eq!(assignment::save(&pool, &first, &channels).await.unwrap(), Save::Saved);
    let after = assignment::setup(&pool).await.unwrap();
    assert_ne!(after.version, Some(version));
    assert_eq!(after.settings.staff.limit, first.settings.staff.limit);

    // The second, from the page as it was opened: refused, and the first one's change stays.
    let mut second = opened.clone();
    second.settings.hours.enabled = !opened.settings.hours.enabled;
    assert_eq!(assignment::save(&pool, &second, &channels).await.unwrap(), Save::Stale);
    let now = assignment::setup(&pool).await.unwrap();
    assert_eq!(now.version, after.version);
    assert_eq!(now.settings.hours.enabled, opened.settings.hours.enabled);
    assert_eq!(now.settings.staff.limit, first.settings.staff.limit);

    // Without a version (a script) it is saved whatever came before; put back what was there.
    let mut back = opened.clone();
    back.version = None;
    assert_eq!(assignment::save(&pool, &back, &channels).await.unwrap(), Save::Saved);
    assert_eq!(
        assignment::setup(&pool).await.unwrap().settings.staff.limit,
        opened.settings.staff.limit
    );
}
