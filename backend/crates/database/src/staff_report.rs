//! Báo cáo nhân viên > Tương tác theo nhân viên: what each person wrote in a range, to whom, and how fast they
//! answered. Days are Vietnam time (UTC+7, no summer time).

use chrono::{DateTime, Utc};
use contracts::{StaffReportDto, StaffReportRowDto};
use sqlx::PgPool;

/// "Xem báo cáo nhân viên" (Phân quyền).
pub const RIGHT: &str = "report.staff";

/// Every person who wrote to a customer of `channels` in `[from, to)`, and the total. A message that could not be
/// sent is not counted. Whole Vietnam days: the range is taken from the day of `from` to the day before `to`
/// (callers give the start of days).
///
/// - Tương tác: the (conversation, Vietnam day) pairs they wrote in; several messages the same day count once.
/// - Khách hàng: the customers of those conversations, new if created in the range.
/// - SĐT mang về: phones of those customers first seen in the range.
/// - Thời gian phản hồi: a message of theirs right after a customer message answers it; the wait runs from the
///   first customer message since our last one.
///
/// Read from `staff_report_daily`, which triggers keep as messages are written (migration
/// 20261223000001_report_rollups): a year is about a million rows, not every message of the year.
pub async fn report(
    pool: &PgPool,
    channels: &[String],
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Result<StaffReportDto, sqlx::Error> {
    let mut tx = crate::report_tx(pool).await?;
    let rows = sqlx::query_as!(
        StaffReportRowDto,
        r#"WITH d AS MATERIALIZED (
               SELECT r.day, r.staff_id, r.conversation_id, c.customer_id, r.replies, r.wait_secs
               FROM staff_report_daily r JOIN conversations c ON c.id = r.conversation_id
               WHERE r.day >= ($1::timestamptz AT TIME ZONE 'Asia/Ho_Chi_Minh')::date
                 AND r.day <= (($2::timestamptz - interval '1 microsecond') AT TIME ZONE 'Asia/Ho_Chi_Minh')::date
                 AND c.channel_id = ANY($3)
           ), sc AS MATERIALIZED (
               SELECT DISTINCT d.staff_id, d.customer_id FROM d
           ), people AS (
               -- A row of d is one (day, person, conversation): a person's interactions are its rows.
               SELECT d.staff_id, 0 AS g, count(*) AS interactions, sum(d.replies) AS replies,
                      sum(d.wait_secs) AS wait_secs
               FROM d GROUP BY d.staff_id
               UNION ALL
               SELECT NULL, 1, (SELECT count(*) FROM (SELECT DISTINCT conversation_id, day FROM d) x),
                      sum(d.replies), sum(d.wait_secs)
               FROM d
           ), custs AS (
               SELECT sc.staff_id, 0 AS g, count(*) AS customers,
                      count(*) FILTER (WHERE cu.created_at >= $1) AS new_customers,
                      count(*) FILTER (WHERE cu.created_at < $1) AS old_customers
               FROM sc JOIN customers cu ON cu.id = sc.customer_id
               GROUP BY sc.staff_id
               UNION ALL
               SELECT NULL, 1, count(*), count(*) FILTER (WHERE cu.created_at >= $1),
                      count(*) FILTER (WHERE cu.created_at < $1)
               FROM (SELECT DISTINCT customer_id FROM sc) u JOIN customers cu ON cu.id = u.customer_id
           ), phones AS (
               SELECT sc.staff_id, 0 AS g, count(DISTINCT (p.customer_id, p.phone)) AS phones
               FROM sc JOIN customer_phones p ON p.customer_id = sc.customer_id
                                             AND p.first_seen_at >= $1 AND p.first_seen_at < $2
               GROUP BY sc.staff_id
               UNION ALL
               SELECT NULL, 1, count(DISTINCT (p.customer_id, p.phone))
               FROM sc JOIN customer_phones p ON p.customer_id = sc.customer_id
                                             AND p.first_seen_at >= $1 AND p.first_seen_at < $2
           )
           SELECT p.staff_id AS "staff_id?",
                  CASE WHEN p.g = 1 THEN 'Tổng' ELSE COALESCE(st.display_name, 'Nhân viên đã xóa') END AS "name!",
                  p.interactions AS "interactions!", COALESCE(cu.customers, 0) AS "customers!",
                  COALESCE(cu.new_customers, 0) AS "new_customers!", COALESCE(cu.old_customers, 0) AS "old_customers!",
                  COALESCE(ph.phones, 0) AS "phones!",
                  CASE WHEN p.replies > 0 THEN round(p.wait_secs / p.replies)::bigint END AS "avg_response_secs?",
                  COALESCE(p.replies, 0)::bigint AS "replies!"
           FROM people p
           LEFT JOIN custs cu ON cu.g = p.g AND cu.staff_id IS NOT DISTINCT FROM p.staff_id
           LEFT JOIN phones ph ON ph.g = p.g AND ph.staff_id IS NOT DISTINCT FROM p.staff_id
           LEFT JOIN staff st ON st.id = p.staff_id
           ORDER BY p.g DESC, p.interactions DESC, 2, p.staff_id"#,
        from,
        to,
        channels,
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut rows = rows.into_iter();
    // The total row is there even of nothing; it comes first.
    let total = rows.next().unwrap_or_else(empty_total);
    Ok(StaffReportDto {
        total,
        rows: rows.collect(),
    })
}

fn empty_total() -> StaffReportRowDto {
    StaffReportRowDto {
        staff_id: None,
        name: "Tổng".into(),
        interactions: 0,
        customers: 0,
        new_customers: 0,
        old_customers: 0,
        phones: 0,
        avg_response_secs: None,
        replies: 0,
    }
}
