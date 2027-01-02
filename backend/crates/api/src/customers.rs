//! Thông tin khách hàng. `GET /conversations/{id}/customer`: the customer of a conversation, with every phone they
//! wrote. `PUT` (right "customer.edit"): the details changed, the others left as they are; 400 invalid, 404 unknown or out of scope,
//! 409 still provisional, 503 retry. Who may see the conversation is checked before (auth::guard).

use actix_web::{HttpResponse, get, put, web};
use contracts::CustomerInput;
use database::contacts;
use serde::Deserialize;

use crate::{
    auth::Me,
    conversations::{db_error, forbidden, not_found},
    replies::{bad_request, not_stored_yet},
    state::AppState,
};

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(show).service(update);
}

#[derive(Deserialize)]
struct ScopeQuery {
    channels: Option<String>,
}

#[get("/conversations/{id}/customer")]
async fn show(state: web::Data<AppState>, me: Me, path: web::Path<i64>, q: web::Query<ScopeQuery>) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    match common::timing::pg(contacts::get(&state.pg, &scope, path.into_inner())).await {
        Ok(Some(customer)) => HttpResponse::Ok().json(customer),
        Ok(None) => not_found(),
        Err(e) => db_error("customers.get", e),
    }
}

#[put("/conversations/{id}/customer")]
async fn update(
    state: web::Data<AppState>,
    me: Me,
    path: web::Path<i64>,
    q: web::Query<ScopeQuery>,
    body: web::Json<CustomerInput>,
) -> HttpResponse {
    let scope = match state.scope(&me.0, q.channels.as_deref()) {
        Ok(s) => s,
        Err(e) => return forbidden(e),
    };
    let input = match domain::clean_customer(body.into_inner()) {
        Ok(v) => v,
        Err(e) => return bad_request(e),
    };
    let conversation_id = path.into_inner();
    if conversation_id < 0 {
        return not_stored_yet();
    }
    match common::timing::pg(contacts::update(&state.pg, &scope, conversation_id, &input)).await {
        Ok(Some(customer)) => HttpResponse::Ok().json(customer),
        Ok(None) => not_found(),
        Err(e) => db_error("customers.update", e),
    }
}
