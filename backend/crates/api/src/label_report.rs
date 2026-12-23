//! Báo cáo > Nhãn hội thoại. `GET /reports/labels/usage` (the labels conversations have, by the day of their last
//! message) and `GET /reports/labels/history` (added and removed, by day). Needs "Xem báo cáo nhãn hội thoại".
//! 400 a range that is not one, 403 no right or a page not served here.

use actix_web::{HttpResponse, get, web};
use chrono::NaiveDate;
use database::{
    assignment::vietnam_day,
    label_report::{self, LabelReportQuery},
};
use serde::Deserialize;

use crate::{
    auth::Me,
    conversations::{db_error, forbidden},
    state::AppState,
};

/// One column a day: three months at most.
pub const MAX_DAYS: i64 = 93;

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(usage).service(history);
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReportQuery {
    /// Days, Vietnam time, both included. Default: today.
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    /// "Theo từng page": one page, or several separated by commas. Absent: every page ("Theo doanh nghiệp").
    channels: Option<String>,
    /// "Chọn nhóm": a label group.
    group: Option<i64>,
}

#[get("/reports/labels/usage")]
async fn usage(state: web::Data<AppState>, me: Me, q: web::Query<ReportQuery>) -> HttpResponse {
    report(&state, &me, &q, false).await
}

#[get("/reports/labels/history")]
async fn history(state: web::Data<AppState>, me: Me, q: web::Query<ReportQuery>) -> HttpResponse {
    report(&state, &me, &q, true).await
}

async fn report(state: &AppState, me: &Me, q: &ReportQuery, of_history: bool) -> HttpResponse {
    if !me.0.can(label_report::RIGHT) {
        return HttpResponse::Forbidden().json(serde_json::json!({
            "error": "no right",
            "message": "Nhóm quyền của bạn không được xem báo cáo nhãn hội thoại."
        }));
    }
    let today = (chrono::Utc::now() + chrono::Duration::hours(7)).date_naive();
    let (from, to) = (q.from.unwrap_or(today), q.to.unwrap_or(today));
    let days = match range_days(from, to) {
        Ok(d) => d,
        Err(message) => {
            return HttpResponse::BadRequest().json(serde_json::json!({ "error": "invalid", "message": message }));
        }
    };
    let channels = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(c) => c,
        Err(e) => return forbidden(e),
    };
    let query = LabelReportQuery {
        from: vietnam_day(from),
        to: vietnam_day(to + chrono::Duration::days(1)),
        days,
        channels: &channels,
        group: q.group,
    };
    let result = if of_history {
        common::timing::pg(label_report::history(&state.pg, &query)).await
    } else {
        common::timing::pg(label_report::usage(&state.pg, &query)).await
    };
    match result {
        Ok(r) => HttpResponse::Ok().json(r),
        Err(e) => db_error(
            if of_history {
                "label_report.history"
            } else {
                "label_report.usage"
            },
            e,
        ),
    }
}

/// How many days `from..=to` is, or why it cannot be asked.
fn range_days(from: NaiveDate, to: NaiveDate) -> Result<usize, &'static str> {
    let days = (to - from).num_days() + 1;
    if days < 1 {
        return Err("Ngày bắt đầu phải trước ngày kết thúc.");
    }
    if days > MAX_DAYS {
        return Err("Chỉ xem được tối đa 3 tháng một lần.");
    }
    Ok(days as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    #[test]
    fn a_range_is_one_to_ninety_three_days() {
        assert_eq!(range_days(day("2026-12-22"), day("2026-12-22")), Ok(1));
        assert_eq!(range_days(day("2026-12-01"), day("2026-12-22")), Ok(22));
        assert_eq!(range_days(day("2026-10-01"), day("2026-12-31")), Ok(92));
        assert!(range_days(day("2026-12-22"), day("2026-12-21")).is_err());
        assert!(range_days(day("2026-09-01"), day("2026-12-31")).is_err());
    }
}
