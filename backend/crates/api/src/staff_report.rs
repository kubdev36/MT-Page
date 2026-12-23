//! Báo cáo nhân viên > Tương tác theo nhân viên. `GET /reports/staff?from=&to=&channels=`. Needs "Xem báo cáo nhân
//! viên". 400 a range that is not one, 403 no right or a page not served here. The tab Chia hội thoại reads
//! `GET /assignment/stats`.

use actix_web::{HttpResponse, get, web};
use chrono::NaiveDate;
use database::{assignment::vietnam_day, staff_report};
use serde::Deserialize;

use crate::{
    auth::Me,
    conversations::{forbidden, report_error},
    state::AppState,
};

/// A year back from today ("12 tháng"), both days included.
pub const MAX_DAYS: i64 = 367;

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(report);
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReportQuery {
    /// Days, Vietnam time, both included. Default: today.
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    /// "Chọn page": comma separated. Absent: every page.
    channels: Option<String>,
}

#[get("/reports/staff")]
async fn report(state: web::Data<AppState>, me: Me, q: web::Query<ReportQuery>) -> HttpResponse {
    if !me.0.can(staff_report::RIGHT) {
        return HttpResponse::Forbidden().json(serde_json::json!({
            "error": "no right",
            "message": "Nhóm quyền của bạn không được xem báo cáo nhân viên."
        }));
    }
    let today = (chrono::Utc::now() + chrono::Duration::hours(7)).date_naive();
    let (from, to) = (q.from.unwrap_or(today), q.to.unwrap_or(today));
    if let Err(message) = check_range(from, to) {
        return HttpResponse::BadRequest().json(serde_json::json!({ "error": "invalid", "message": message }));
    }
    let channels = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(c) => c,
        Err(e) => return forbidden(e),
    };
    let (start, end) = (vietnam_day(from), vietnam_day(to + chrono::Duration::days(1)));
    match common::timing::pg(staff_report::report(&state.pg, &channels, start, end)).await {
        Ok(r) => HttpResponse::Ok().json(r),
        Err(e) => report_error("staff_report.report", e),
    }
}

fn check_range(from: NaiveDate, to: NaiveDate) -> Result<(), &'static str> {
    let days = (to - from).num_days() + 1;
    if days < 1 {
        return Err("Ngày bắt đầu phải trước ngày kết thúc.");
    }
    if days > MAX_DAYS {
        return Err("Chỉ xem được tối đa 1 năm một lần.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    #[test]
    fn a_range_is_one_day_to_a_year() {
        assert!(check_range(day("2026-12-22"), day("2026-12-22")).is_ok());
        assert!(check_range(day("2025-12-21"), day("2026-12-22")).is_ok());
        assert!(check_range(day("2026-12-22"), day("2026-12-21")).is_err());
        assert!(check_range(day("2025-12-01"), day("2026-12-22")).is_err());
    }
}
