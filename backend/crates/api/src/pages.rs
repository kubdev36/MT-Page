//! Chọn các pages cần quản lý. `GET /pages`: the connected pages the person may work on (Phân quyền page, Cài đặt >
//! Nhân viên), with the ones they chose. `PUT /pages/selection` `{"channels": [...]}`: the person's own choice, so
//! only signing in is needed (see `auth::required_right`). 400 nothing chosen, or a page that is not connected or not
//! theirs.

use actix_web::{HttpResponse, get, put, web};
use database::pages;
use serde::Deserialize;

use crate::{auth::Me, conversations::db_error, state::AppState};

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(list).service(select);
}

#[get("/pages")]
async fn list(state: web::Data<AppState>, me: Me) -> HttpResponse {
    match pages::list(&state.pg, me.0.id, &state.allowed_pages(&me.0)).await {
        Ok(p) => HttpResponse::Ok().json(p),
        Err(e) => db_error("pages.list", e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectBody {
    channels: Vec<String>,
}

#[put("/pages/selection")]
async fn select(state: web::Data<AppState>, me: Me, body: web::Json<SelectBody>) -> HttpResponse {
    let channels = match chosen(&body.channels, &state.allowed_pages(&me.0)) {
        Ok(c) => c,
        Err(message) => {
            return HttpResponse::BadRequest().json(serde_json::json!({ "error": "invalid", "message": message }));
        }
    };
    match pages::select(&state.pg, me.0.id, &channels).await {
        Ok(()) => HttpResponse::NoContent().finish(),
        Err(e) => db_error("pages.select", e),
    }
}

/// The pages chosen, once each, all of them pages the person may work on (`allowed`); at least one.
fn chosen(picked: &[String], allowed: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for c in picked.iter().map(|c| c.trim()) {
        if !allowed.iter().any(|k| k == c) {
            return Err(format!(
                "Page '{c}' chưa được kết nối, hoặc bạn chưa được giao page này."
            ));
        }
        if !out.iter().any(|o| o == c) {
            out.push(c.to_string());
        }
    }
    if out.is_empty() {
        return Err("Hãy chọn ít nhất một page.".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_least_one_connected_page_once() {
        let connected = vec!["oa-1".to_string(), "oa-2".to_string()];
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            chosen(&s(&["oa-2", " oa-1", "oa-2"]), &connected),
            Ok(s(&["oa-2", "oa-1"]))
        );
        assert!(chosen(&[], &connected).is_err());
        assert!(chosen(&s(&["oa-3"]), &connected).is_err());
    }
}
