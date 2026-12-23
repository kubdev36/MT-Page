//! Cài đặt > Lịch sử đăng nhập/đăng xuất. `GET /login-history?from=&to=&kind=&offset=&limit=`. Needs "Xem lịch sử
//! đăng nhập/đăng xuất". 400 a range or kind that is not one, 403 no right.

use actix_web::{HttpResponse, get, web};
use chrono::NaiveDate;
use database::{assignment::vietnam_day, login_history, staff::LOGIN_EVENTS_KEEP_DAYS};
use serde::Deserialize;

use crate::{auth::Me, conversations::db_error, state::AppState};

/// A page of the table.
const PAGE: i64 = 50;
/// "Xuất excel" asks for everything at once: the events of the days kept are far fewer than this.
const MAX_LIMIT: i64 = 20_000;

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(list);
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListQuery {
    /// Days, Vietnam time, both included. Default: today.
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    /// "Loại log": login | logout | refused. Absent: all.
    kind: Option<String>,
    offset: Option<i64>,
    limit: Option<i64>,
}

#[get("/login-history")]
async fn list(state: web::Data<AppState>, me: Me, q: web::Query<ListQuery>) -> HttpResponse {
    if !me.0.can(login_history::RIGHT) {
        return HttpResponse::Forbidden().json(serde_json::json!({
            "error": "no right",
            "message": "Nhóm quyền của bạn không được xem lịch sử đăng nhập/đăng xuất."
        }));
    }
    let invalid =
        |message: &str| HttpResponse::BadRequest().json(serde_json::json!({ "error": "invalid", "message": message }));
    let today = (chrono::Utc::now() + chrono::Duration::hours(7)).date_naive();
    let (from, to) = (q.from.unwrap_or(today), q.to.unwrap_or(today));
    if let Err(message) = check_range(from, to) {
        return invalid(message);
    }
    let kind = match q.kind.as_deref() {
        None | Some("") => None,
        Some(k) => match login_history::Kind::parse(k) {
            Some(k) => Some(k),
            None => return invalid("Loại log không hợp lệ."),
        },
    };
    let (offset, limit) = (q.offset.unwrap_or(0), q.limit.unwrap_or(PAGE));
    if offset < 0 || !(1..=MAX_LIMIT).contains(&limit) {
        return invalid("offset, limit không hợp lệ.");
    }
    let (start, end) = (vietnam_day(from), vietnam_day(to + chrono::Duration::days(1)));
    match common::timing::pg(login_history::list(&state.pg, start, end, kind, offset, limit)).await {
        Ok(r) => HttpResponse::Ok().json(r),
        Err(e) => db_error("login_history.list", e),
    }
}

/// Any range within the days kept: older events are gone anyway.
fn check_range(from: NaiveDate, to: NaiveDate) -> Result<(), &'static str> {
    if to < from {
        return Err("Ngày bắt đầu phải trước ngày kết thúc.");
    }
    if (to - from).num_days() + 1 > i64::from(LOGIN_EVENTS_KEEP_DAYS) + 1 {
        return Err("Lịch sử chỉ được giữ 90 ngày gần nhất.");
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
    fn a_range_is_one_day_to_the_days_kept() {
        assert!(check_range(day("2026-12-23"), day("2026-12-23")).is_ok());
        assert!(check_range(day("2026-09-24"), day("2026-12-23")).is_ok());
        assert!(check_range(day("2026-09-22"), day("2026-12-23")).is_err());
        assert!(check_range(day("2026-12-23"), day("2026-12-22")).is_err());
    }
}
