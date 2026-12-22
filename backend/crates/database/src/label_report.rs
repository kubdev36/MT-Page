//! Báo cáo > Nhãn hội thoại: the labels the conversations have, by the day of their last message, and the
//! history of adding and removing them, by day. Days are Vietnam time (UTC+7, no summer time).

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use contracts::{LabelReportDto, LabelReportRowDto};
use sqlx::PgPool;

/// "Xem báo cáo nhãn hội thoại" (Phân quyền).
pub const RIGHT: &str = "report.labels";

/// What one request asks.
pub struct LabelReportQuery<'a> {
    /// Start of the first day and of the day after the last, Vietnam time: `days` days apart.
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub days: usize,
    /// The pages counted: their conversations only.
    pub channels: &'a [String],
    /// "Chọn nhóm": the labels of this group only. A deleted label belongs to none, so it is left out then.
    pub group: Option<i64>,
}

/// One (label, day) of a query, before being folded into rows.
struct Cell {
    label_id: i64,
    name: String,
    group_id: Option<i64>,
    day: i32,
    added: i64,
    removed: i64,
}

/// "Nhãn hội thoại": each label the conversations have now, counted on the day of their last message (the
/// customer's or ours) when that day is in the range. A deleted label is not counted: it is no label any more.
pub async fn usage(pool: &PgPool, q: &LabelReportQuery<'_>) -> Result<LabelReportDto, sqlx::Error> {
    let cells = sqlx::query_as!(
        Cell,
        r#"SELECT l.id AS "label_id!", l.name AS "name!", l.group_id AS "group_id?",
                  floor(extract(epoch FROM c.last_message_at - $1) / 86400)::int AS "day!",
                  count(*) AS "added!", 0::bigint AS "removed!"
           FROM conversations c
           CROSS JOIN LATERAL unnest(c.label_ids) AS x(label_id)
           JOIN labels l ON l.id = x.label_id
           WHERE c.label_ids <> '{}' AND c.last_message_at >= $1 AND c.last_message_at < $2
             AND c.channel_id = ANY($3) AND ($4::bigint IS NULL OR l.group_id = $4)
           GROUP BY l.id, l.name, l.group_id, 4"#,
        q.from,
        q.to,
        q.channels,
        q.group,
    )
    .fetch_all(pool)
    .await?;
    Ok(fold(cells, q.days, false))
}

/// "Lịch sử gắn gỡ nhãn": each time a label was added or removed in the range, on the day it was. A deleted label
/// keeps its rows, under the name it had then.
pub async fn history(pool: &PgPool, q: &LabelReportQuery<'_>) -> Result<LabelReportDto, sqlx::Error> {
    let cells = sqlx::query_as!(
        Cell,
        r#"SELECT e.label_id AS "label_id!",
                  COALESCE(l.name, (array_agg(e.label_name ORDER BY e.id DESC))[1]) AS "name!",
                  l.group_id AS "group_id?",
                  floor(extract(epoch FROM e.created_at - $1) / 86400)::int AS "day!",
                  count(*) FILTER (WHERE e.action = 'added') AS "added!",
                  count(*) FILTER (WHERE e.action = 'removed') AS "removed!"
           FROM conversation_label_events e
           JOIN conversations c ON c.id = e.conversation_id
           LEFT JOIN labels l ON l.id = e.label_id
           WHERE e.created_at >= $1 AND e.created_at < $2
             AND c.channel_id = ANY($3) AND ($4::bigint IS NULL OR l.group_id = $4)
           GROUP BY e.label_id, l.name, l.group_id, 4
           ORDER BY 4 DESC"#,
        q.from,
        q.to,
        q.channels,
        q.group,
    )
    .fetch_all(pool)
    .await?;
    Ok(fold(cells, q.days, true))
}

/// One row per label, its days filled in; most used first, then by name. `history`: `total` is added plus removed,
/// and the name of a deleted label is the one of its latest day (cells come latest first).
fn fold(cells: Vec<Cell>, days: usize, history: bool) -> LabelReportDto {
    let mut rows: Vec<LabelReportRowDto> = Vec::new();
    let mut at: HashMap<i64, usize> = HashMap::new();
    for c in cells {
        // Always in range (the WHERE); one at the edge of a second is left out rather than miscounted.
        let Some(day) = usize::try_from(c.day).ok().filter(|d| *d < days) else {
            continue;
        };
        let i = *at.entry(c.label_id).or_insert_with(|| {
            rows.push(LabelReportRowDto {
                label_id: c.label_id,
                name: c.name.clone(),
                group_id: c.group_id,
                total: 0,
                added: 0,
                removed: 0,
                by_day: vec![0; days],
            });
            rows.len() - 1
        });
        let row = &mut rows[i];
        let n = c.added + c.removed;
        row.total += n;
        if history {
            row.added += c.added;
            row.removed += c.removed;
        }
        row.by_day[day] += n;
    }
    rows.sort_by(|a, b| {
        b.total
            .cmp(&a.total)
            .then_with(|| a.name.cmp(&b.name))
            .then(a.label_id.cmp(&b.label_id))
    });
    LabelReportDto { days, rows }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(label_id: i64, name: &str, day: i32, added: i64, removed: i64) -> Cell {
        Cell {
            label_id,
            name: name.into(),
            group_id: Some(1),
            day,
            added,
            removed,
        }
    }

    #[test]
    fn rows_by_label_with_their_days_most_used_first() {
        let r = fold(
            vec![
                cell(1, "A", 2, 1, 0),
                cell(2, "B", 0, 3, 1),
                cell(1, "A", 0, 1, 0),
                cell(3, "C", 9, 5, 0),
            ],
            3,
            true,
        );
        assert_eq!(r.days, 3);
        let got: Vec<(i64, i64, i64, i64, Vec<i64>)> = r
            .rows
            .iter()
            .map(|x| (x.label_id, x.total, x.added, x.removed, x.by_day.clone()))
            .collect();
        // C: only on a day out of range, so not there at all.
        assert_eq!(got, vec![(2, 4, 3, 1, vec![4, 0, 0]), (1, 2, 2, 0, vec![1, 0, 1])]);
    }

    #[test]
    fn usage_has_no_added_or_removed_and_ties_go_by_name() {
        let r = fold(vec![cell(5, "Zalo", 0, 2, 0), cell(4, "An", 1, 2, 0)], 2, false);
        assert_eq!(
            r.rows.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(),
            ["An", "Zalo"]
        );
        assert!(r.rows.iter().all(|x| x.added == 0 && x.removed == 0));
    }
}
