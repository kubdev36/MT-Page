//! Báo cáo nhân viên > Tương tác theo nhân viên: what each person wrote in a range, to whom, and how fast they
//! answered. Days are Vietnam time (UTC+7, no summer time).

use chrono::{DateTime, Utc};
use contracts::{StaffReportDto, StaffReportRowDto};
use sqlx::PgPool;

/// "Xem báo cáo nhân viên" (Phân quyền).
pub const RIGHT: &str = "report.staff";

/// Every person who wrote to a customer of `channels` in `[from, to)`, and the total. A message that could not be
/// sent is not counted.
///
/// - Tương tác: the (conversation, Vietnam day) pairs they wrote in; several messages the same day count once.
/// - Khách hàng: the customers of those conversations, new if created in the range.
/// - SĐT mang về: phones of those customers first seen in the range.
/// - Thời gian phản hồi: a message of theirs right after a customer message answers it; the wait runs from the
///   first customer message since our last one.
pub async fn report(
    pool: &PgPool,
    channels: &[String],
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Result<StaffReportDto, sqlx::Error> {
    let rows = sqlx::query_as!(
        StaffReportRowDto,
        r#"WITH sent AS (
               SELECT m.id, m.staff_id, m.conversation_id, m.sent_at, c.customer_id,
                      (m.sent_at AT TIME ZONE 'Asia/Ho_Chi_Minh')::date AS day
               FROM messages m JOIN conversations c ON c.id = m.conversation_id
               WHERE m.staff_id IS NOT NULL AND m.direction = 'outbound' AND m.delivery_status <> 'failed'
                 AND m.sent_at >= $1 AND m.sent_at < $2 AND c.channel_id = ANY($3)
           ), people AS (
               SELECT s.staff_id, GROUPING(s.staff_id) AS g,
                      count(DISTINCT (s.conversation_id, s.day)) AS interactions,
                      count(DISTINCT s.customer_id) AS customers,
                      count(DISTINCT s.customer_id) FILTER (WHERE cu.created_at >= $1) AS new_customers,
                      count(DISTINCT s.customer_id) FILTER (WHERE cu.created_at < $1) AS old_customers
               FROM sent s JOIN customers cu ON cu.id = s.customer_id
               GROUP BY GROUPING SETS ((s.staff_id), ())
           ), phones AS (
               SELECT d.staff_id, GROUPING(d.staff_id) AS g, count(DISTINCT (p.customer_id, p.phone)) AS phones
               FROM (SELECT DISTINCT staff_id, customer_id FROM sent) d
               JOIN customer_phones p ON p.customer_id = d.customer_id
                                     AND p.first_seen_at >= $1 AND p.first_seen_at < $2
               GROUP BY GROUPING SETS ((d.staff_id), ())
           ), waits AS (
               SELECT s.staff_id, EXTRACT(EPOCH FROM s.sent_at - w.first_in)::float8 AS secs
               FROM sent s
               CROSS JOIN LATERAL (
                   SELECT p.direction FROM messages p
                   WHERE p.conversation_id = s.conversation_id AND (p.sent_at, p.id) < (s.sent_at, s.id)
                     AND p.delivery_status IS DISTINCT FROM 'failed'
                   ORDER BY p.sent_at DESC, p.id DESC LIMIT 1) prev
               CROSS JOIN LATERAL (
                   SELECT min(i.sent_at) AS first_in FROM messages i
                   WHERE i.conversation_id = s.conversation_id AND i.direction = 'inbound'
                     AND (i.sent_at, i.id) < (s.sent_at, s.id)
                     AND i.sent_at >= COALESCE((SELECT max(o.sent_at) FROM messages o
                                                WHERE o.conversation_id = s.conversation_id
                                                  AND o.direction = 'outbound'
                                                  AND o.delivery_status IS DISTINCT FROM 'failed'
                                                  AND (o.sent_at, o.id) < (s.sent_at, s.id)), '-infinity')) w
               WHERE prev.direction = 'inbound' AND w.first_in IS NOT NULL
           ), answers AS (
               SELECT staff_id, GROUPING(staff_id) AS g, round(avg(GREATEST(secs, 0)))::bigint AS avg_secs,
                      count(*) AS replies
               FROM waits
               GROUP BY GROUPING SETS ((staff_id), ())
           )
           SELECT p.staff_id AS "staff_id?",
                  CASE WHEN p.g = 1 THEN 'Tổng' ELSE COALESCE(st.display_name, 'Nhân viên đã xóa') END AS "name!",
                  p.interactions AS "interactions!", p.customers AS "customers!",
                  p.new_customers AS "new_customers!", p.old_customers AS "old_customers!",
                  COALESCE(ph.phones, 0) AS "phones!", a.avg_secs AS "avg_response_secs?",
                  COALESCE(a.replies, 0) AS "replies!"
           FROM people p
           LEFT JOIN phones ph ON ph.g = p.g AND ph.staff_id IS NOT DISTINCT FROM p.staff_id
           LEFT JOIN answers a ON a.g = p.g AND a.staff_id IS NOT DISTINCT FROM p.staff_id
           LEFT JOIN staff st ON st.id = p.staff_id
           ORDER BY p.g DESC, p.interactions DESC, 2, p.staff_id"#,
        from,
        to,
        channels,
    )
    .fetch_all(pool)
    .await?;
    let mut rows = rows.into_iter();
    // GROUPING SETS give the total even of nothing; it comes first.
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
