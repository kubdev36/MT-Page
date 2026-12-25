//! The staff page (Cài đặt > Nhân viên). Needs the right staff.manage (the director group always has it): 403 otherwise.
//! `GET /staff` lists the accounts; `POST /staff` adds one (201, 409 username taken); `PUT /staff/{username}`
//! renames, moves to another permission group, locks or unlocks, sets the login hours and the pages (Phân quyền page:
//! `pageAccess` `{"all": true}` or `{"all": false, "channels": [...]}`) (204, 404, 409 on one's own role or lock);
//! `PUT /staff/{username}/password` sets a new password and signs that person out everywhere (204, 404);
//! `DELETE /staff/{username}` removes the account and its sessions (204, 404, 409 on one's own).
//! A lock or a new password reaches a session up to SESSION_CACHE_FOR late, as with the CLI.

use actix_web::{HttpResponse, delete, get, post, put, web};
use contracts::{LoginHoursDto, PageAccessDto, PermissionGroupDto, RightDto, StaffDto};
use database::{
    permission_groups,
    staff::{self, AddStaff, GroupRef, Role, SetGroup},
};
use serde::Deserialize;

use crate::{
    auth::{MAX_PASSWORD, MIN_PASSWORD, Me, hash_password},
    conversations::db_error,
    staff_cli::clean_username,
    state::AppState,
};

const MAX_NAME: usize = 100;

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(list)
        .service(add)
        .service(update)
        .service(reset_password)
        .service(remove)
        .service(groups)
        .service(create_group)
        .service(update_group)
        .service(delete_group)
        .service(set_right);
}

fn refused(me: &Me) -> Option<HttpResponse> {
    (!me.0.can(permission_groups::STAFF_MANAGE)).then(|| {
        HttpResponse::Forbidden().json(serde_json::json!({
            "error": "no right",
            "message": "Nhóm quyền của bạn không được quản lý nhân viên.",
        }))
    })
}

fn invalid(message: &str) -> HttpResponse {
    HttpResponse::BadRequest().json(serde_json::json!({ "error": "invalid", "message": message }))
}

fn directors_only() -> HttpResponse {
    HttpResponse::Forbidden().json(serde_json::json!({
        "error": "director only",
        "message": "Chỉ Giám đốc được thay đổi tài khoản Giám đốc hay đưa người vào nhóm Giám đốc.",
    }))
}

fn wider_than_me(message: &str) -> HttpResponse {
    HttpResponse::Forbidden().json(serde_json::json!({ "error": "wider than you", "message": message }))
}

/// staff.manage can be given to any group, and the director group has every right: someone of another group must
/// not reach more than they have through an account they manage, by signing in as it. So someone who is not a
/// director acts only on accounts and groups within their own rights and pages:
/// - a director account, or the director group: refused (only a director changes, signs out or removes a director);
/// - `target`, the account acted on: refused if its group has a right they lack, or it works on a page they do not;
/// - `group`, the group it is put in: refused if it has a right they lack;
/// - `pages`, the pages it is given: refused if they are more than theirs.
async fn reach_guard(
    state: &AppState,
    me: &Me,
    target: Option<&str>,
    group: Option<i64>,
    pages: Option<&(bool, Vec<String>)>,
) -> Result<Option<HttpResponse>, sqlx::Error> {
    if me.0.role == Role::Director {
        return Ok(None);
    }
    let rights_beyond = "Bạn chỉ quản lý được tài khoản và nhóm quyền không có quyền nào vượt quá quyền của chính bạn.";
    let pages_beyond = "Bạn chỉ quản lý được tài khoản làm trên những page mà chính bạn được làm.";
    if let Some(username) = target {
        if staff::credentials(&state.pg, username)
            .await?
            .is_some_and(|c| c.role == "director")
        {
            return Ok(Some(directors_only()));
        }
        let more_rights: bool = sqlx::query_scalar(
            r#"SELECT EXISTS (SELECT 1 FROM staff s JOIN permission_group_rights r ON r.group_id = s.group_id
                              WHERE s.username = $1 AND NOT (r."right" = ANY($2)))"#,
        )
        .bind(username)
        .bind(&me.0.rights)
        .fetch_one(&state.pg)
        .await?;
        if more_rights {
            return Ok(Some(wider_than_me(rights_beyond)));
        }
        if let Some(mine) = &me.0.pages {
            let more_pages: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM staff s WHERE s.username = $1 AND (s.all_pages
                                OR EXISTS (SELECT 1 FROM staff_page_access p
                                           WHERE p.staff_id = s.id AND NOT (p.channel_id = ANY($2)))))",
            )
            .bind(username)
            .bind(mine)
            .fetch_one(&state.pg)
            .await?;
            if more_pages {
                return Ok(Some(wider_than_me(pages_beyond)));
            }
        }
    }
    if let Some(id) = group {
        let kind: Option<String> = sqlx::query_scalar("SELECT kind FROM permission_groups WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.pg)
            .await?;
        if kind.as_deref() == Some("director") {
            return Ok(Some(directors_only()));
        }
        let more_rights: bool = sqlx::query_scalar(
            r#"SELECT EXISTS (SELECT 1 FROM permission_group_rights WHERE group_id = $1 AND NOT ("right" = ANY($2)))"#,
        )
        .bind(id)
        .bind(&me.0.rights)
        .fetch_one(&state.pg)
        .await?;
        if more_rights {
            return Ok(Some(wider_than_me(rights_beyond)));
        }
    }
    if let (Some(mine), Some((all, channels))) = (&me.0.pages, pages)
        && (*all || channels.iter().any(|c| !mine.contains(c)))
    {
        return Ok(Some(wider_than_me(pages_beyond)));
    }
    Ok(None)
}

/// Phân quyền page as asked: every page, or the connected pages listed (once each, at least one).
fn parse_page_access(p: &PageAccessDto, connected: &[String]) -> Result<(bool, Vec<String>), String> {
    if p.all {
        return Ok((true, Vec::new()));
    }
    let mut out: Vec<String> = Vec::new();
    for c in p.channels.iter().map(|c| c.trim()) {
        if !connected.iter().any(|k| k == c) {
            return Err(format!("Page '{c}' chưa được kết nối."));
        }
        if !out.iter().any(|o| o == c) {
            out.push(c.to_string());
        }
    }
    if out.is_empty() {
        return Err("Hãy giao ít nhất một page, hoặc chọn Tất cả page.".into());
    }
    Ok((false, out))
}

fn no_account() -> HttpResponse {
    HttpResponse::NotFound().json(serde_json::json!({ "error": "not found", "message": "Không có tài khoản này." }))
}

fn no_group() -> HttpResponse {
    HttpResponse::BadRequest().json(serde_json::json!({
        "error": "group",
        "message": "Nhóm quyền này không còn hoặc đã ngừng hoạt động.",
    }))
}

fn clean_name(raw: &str) -> Result<String, Box<HttpResponse>> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME {
        return Err(Box::new(invalid("Tên hiển thị cần 1 đến 100 ký tự.")));
    }
    Ok(name.to_string())
}

/// Argon2 off the request threads.
async fn hashed(password: String) -> Result<String, Box<HttpResponse>> {
    let n = password.chars().count();
    if !(MIN_PASSWORD..=MAX_PASSWORD).contains(&n) {
        return Err(Box::new(invalid(&format!(
            "Mật khẩu cần {MIN_PASSWORD} đến {MAX_PASSWORD} ký tự."
        ))));
    }
    match web::block(move || hash_password(&password)).await {
        Ok(Ok(h)) => Ok(h),
        _ => Err(Box::new(
            HttpResponse::InternalServerError().json(serde_json::json!({ "error": "hash" })),
        )),
    }
}

#[get("/staff")]
async fn list(state: web::Data<AppState>, me: Me) -> HttpResponse {
    if let Some(r) = refused(&me) {
        return r;
    }
    match staff::list(&state.pg).await {
        Ok(rows) => {
            let items: Vec<StaffDto> = rows
                .into_iter()
                .map(|s| StaffDto {
                    id: s.id,
                    username: s.username,
                    display_name: s.display_name,
                    role: Role::parse(&s.role).unwrap_or(Role::Agent).as_str().to_string(),
                    group_id: s.group_id,
                    group_name: s.group_name,
                    locked: s.locked,
                    last_seen_at: s.last_seen_at,
                    last_login_at: s.last_login_at,
                    created_at: s.created_at,
                    login_hours: LoginHoursDto {
                        enabled: s.login_hours,
                        from: s.login_from,
                        to: s.login_to,
                    },
                    page_access: PageAccessDto {
                        all: s.all_pages,
                        channels: s.pages,
                    },
                })
                .collect();
            HttpResponse::Ok().json(serde_json::json!({ "items": items }))
        }
        Err(e) => db_error("staff.list", e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddInput {
    username: String,
    display_name: String,
    password: String,
    group_id: i64,
}

#[post("/staff")]
async fn add(state: web::Data<AppState>, me: Me, body: web::Json<AddInput>) -> HttpResponse {
    if let Some(r) = refused(&me) {
        return r;
    }
    let input = body.into_inner();
    let Ok(username) = clean_username(&input.username) else {
        return invalid("Tên đăng nhập cần 3 đến 50 ký tự: chữ thường không dấu, số, dấu chấm, gạch ngang, gạch dưới.");
    };
    match reach_guard(&state, &me, None, Some(input.group_id), None).await {
        Ok(None) => {}
        Ok(Some(r)) => return r,
        Err(e) => return db_error("staff.add", e),
    }
    let name = match clean_name(&input.display_name) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let hash = match hashed(input.password).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    // A new account works on every page; made by someone with only some, it gets theirs.
    let pages = (me.0.role != Role::Director).then_some(me.0.pages.as_deref()).flatten();
    match staff::add_on_pages(&state.pg, &username, &name, &hash, GroupRef::Id(input.group_id), pages).await {
        Ok(AddStaff::Added(id)) => {
            tracing::info!(
                stage = "staff.add",
                by = me.0.id,
                staff_id = id,
                group_id = input.group_id,
                "staff added"
            );
            HttpResponse::Created().json(serde_json::json!({ "id": id }))
        }
        Ok(AddStaff::UsernameTaken) => HttpResponse::Conflict().json(serde_json::json!({
            "error": "username taken",
            "conflict": "username",
            "message": "Tên đăng nhập này đã có.",
        })),
        Ok(AddStaff::NoGroup) => no_group(),
        Err(e) => db_error("staff.add", e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateInput {
    display_name: Option<String>,
    group_id: Option<i64>,
    locked: Option<bool>,
    login_hours: Option<LoginHoursDto>,
    page_access: Option<PageAccessDto>,
}

#[put("/staff/{username}")]
async fn update(
    state: web::Data<AppState>,
    me: Me,
    path: web::Path<String>,
    body: web::Json<UpdateInput>,
) -> HttpResponse {
    if let Some(r) = refused(&me) {
        return r;
    }
    let Ok(username) = clean_username(&path.into_inner()) else {
        return no_account();
    };
    let input = body.into_inner();
    let name = match input.display_name.as_deref().map(clean_name).transpose() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    if let Some(h) = &input.login_hours
        && (!(0..1440).contains(&h.from) || !(0..1440).contains(&h.to) || h.from == h.to)
    {
        return invalid("Giờ bắt đầu và giờ kết thúc phải khác nhau.");
    }
    let page_access = match input
        .page_access
        .as_ref()
        .map(|p| parse_page_access(p, &state.channels.ids()))
        .transpose()
    {
        Ok(v) => v,
        Err(message) => return invalid(&message),
    };
    // So that there is always a director left to undo it; and the hours a director gave are not lifted by oneself.
    if username == me.0.username
        && (input.group_id.is_some()
            || input.locked == Some(true)
            || (input.login_hours.is_some() && me.0.role != Role::Director))
    {
        return HttpResponse::Conflict().json(serde_json::json!({
            "error": "self",
            "conflict": "self",
            "message": "Không tự khóa, tự đổi nhóm quyền hay tự đổi giờ đăng nhập của chính mình được.",
        }));
    }
    match reach_guard(&state, &me, Some(&username), input.group_id, page_access.as_ref()).await {
        Ok(None) => {}
        Ok(Some(r)) => return r,
        Err(e) => return db_error("staff.update", e),
    }
    let pg = &state.pg;
    let done = async {
        if let Some(group_id) = input.group_id {
            match staff::set_group(pg, &username, GroupRef::Id(group_id)).await? {
                SetGroup::Done => {}
                SetGroup::NoAccount => return Ok(Some(false)),
                SetGroup::NoGroup => return Ok(None),
            }
        }
        if let Some(name) = &name
            && !staff::rename(pg, &username, name).await?
        {
            return Ok(Some(false));
        }
        if let Some(h) = &input.login_hours
            && !staff::set_login_hours(pg, &username, h.enabled, h.from, h.to).await?
        {
            return Ok(Some(false));
        }
        if let Some((all, channels)) = &page_access
            && !staff::set_pages(pg, &username, *all, channels).await?
        {
            return Ok(Some(false));
        }
        if let Some(locked) = input.locked
            && staff::set_locked(pg, &username, locked).await?.is_none()
        {
            return Ok(Some(false));
        }
        staff::credentials(pg, &username).await.map(|c| Some(c.is_some()))
    };
    match done.await {
        Ok(Some(true)) => {
            tracing::info!(stage = "staff.update", by = me.0.id, username, group_id = ?input.group_id, locked = ?input.locked, "staff changed");
            HttpResponse::NoContent().finish()
        }
        Ok(Some(false)) => no_account(),
        Ok(None) => no_group(),
        Err(e) => db_error("staff.update", e),
    }
}

#[derive(Deserialize)]
struct PasswordInput {
    password: String,
}

#[put("/staff/{username}/password")]
async fn reset_password(
    state: web::Data<AppState>,
    me: Me,
    path: web::Path<String>,
    body: web::Json<PasswordInput>,
) -> HttpResponse {
    if let Some(r) = refused(&me) {
        return r;
    }
    let Ok(username) = clean_username(&path.into_inner()) else {
        return no_account();
    };
    match reach_guard(&state, &me, Some(&username), None, None).await {
        Ok(None) => {}
        Ok(Some(r)) => return r,
        Err(e) => return db_error("staff.password", e),
    }
    let hash = match hashed(body.into_inner().password).await {
        Ok(v) => v,
        Err(r) => return *r,
    };
    match staff::set_password(&state.pg, &username, &hash).await {
        Ok(true) => {
            tracing::info!(stage = "staff.password", by = me.0.id, username, "password reset");
            HttpResponse::NoContent().finish()
        }
        Ok(false) => no_account(),
        Err(e) => db_error("staff.password", e),
    }
}

#[delete("/staff/{username}")]
async fn remove(state: web::Data<AppState>, me: Me, path: web::Path<String>) -> HttpResponse {
    if let Some(r) = refused(&me) {
        return r;
    }
    let Ok(username) = clean_username(&path.into_inner()) else {
        return no_account();
    };
    if username == me.0.username {
        return HttpResponse::Conflict().json(serde_json::json!({
            "error": "self",
            "conflict": "self",
            "message": "Không tự xóa tài khoản của chính mình được.",
        }));
    }
    match reach_guard(&state, &me, Some(&username), None, None).await {
        Ok(None) => {}
        Ok(Some(r)) => return r,
        Err(e) => return db_error("staff.delete", e),
    }
    match staff::delete(&state.pg, &username).await {
        Ok(true) => {
            tracing::info!(stage = "staff.delete", by = me.0.id, username, "staff deleted");
            HttpResponse::NoContent().finish()
        }
        Ok(false) => no_account(),
        Err(e) => db_error("staff.delete", e),
    }
}

// Nhóm quyền. `GET /permission-groups` (with the rights catalog of Phân quyền; PUT
// /permission-groups/{id}/rights/{key} gives or takes one) (201/409 on POST, 204/400/404/409 on PUT and DELETE). The two built-in
// groups cannot be renamed, stopped or deleted (409 "built-in"); a group with staff in it cannot be deleted (409
// "in use"). Needs staff.manage, like the staff list.

const MAX_GROUP_NAME: usize = 50;

fn clean_group_name(raw: &str) -> Result<String, Box<HttpResponse>> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > MAX_GROUP_NAME {
        return Err(Box::new(invalid("Tên nhóm quyền cần 1 đến 50 ký tự.")));
    }
    Ok(name.to_string())
}

fn group_answer(change: permission_groups::Change) -> HttpResponse {
    use permission_groups::Change;
    let conflict = |code: &str, message: &str| {
        HttpResponse::Conflict().json(serde_json::json!({ "error": code, "conflict": code, "message": message }))
    };
    match change {
        Change::Done => HttpResponse::NoContent().finish(),
        Change::NotFound => HttpResponse::NotFound()
            .json(serde_json::json!({ "error": "not found", "message": "Không có nhóm quyền này." })),
        Change::BuiltIn => conflict("built-in", "Không sửa hay xóa được nhóm quyền mặc định."),
        Change::NameTaken => conflict("name", "Tên nhóm quyền này đã có."),
        Change::Kept => conflict("kept", "Nhóm Giám đốc luôn có quyền quản lý nhân viên."),
        Change::InUse => conflict(
            "in use",
            "Nhóm quyền còn nhân viên: hãy chuyển họ sang nhóm khác trước khi xóa.",
        ),
    }
}

#[get("/permission-groups")]
async fn groups(state: web::Data<AppState>, me: Me) -> HttpResponse {
    if let Some(r) = refused(&me) {
        return r;
    }
    match permission_groups::list(&state.pg).await {
        Ok(rows) => {
            let items: Vec<PermissionGroupDto> = rows
                .into_iter()
                .map(|g| PermissionGroupDto {
                    id: g.id,
                    name: g.name,
                    rights: permission_groups::rights_of(&g.kind, g.rights),
                    kind: g.kind,
                    active: g.active,
                    staff_count: g.staff_count,
                })
                .collect();
            let rights: Vec<RightDto> = permission_groups::RIGHTS
                .iter()
                .map(|(section, key, label)| RightDto {
                    section: section.to_string(),
                    key: key.to_string(),
                    label: label.to_string(),
                })
                .collect();
            HttpResponse::Ok().json(serde_json::json!({ "items": items, "rights": rights }))
        }
        Err(e) => db_error("groups.list", e),
    }
}

#[derive(Deserialize)]
struct GroupInput {
    name: String,
}

#[post("/permission-groups")]
async fn create_group(state: web::Data<AppState>, me: Me, body: web::Json<GroupInput>) -> HttpResponse {
    if let Some(r) = refused(&me) {
        return r;
    }
    let name = match clean_group_name(&body.name) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    match permission_groups::create(&state.pg, &name).await {
        Ok(permission_groups::Create::Created(id)) => {
            tracing::info!(
                stage = "groups.create",
                by = me.0.id,
                group_id = id,
                "permission group added"
            );
            HttpResponse::Created().json(serde_json::json!({ "id": id }))
        }
        Ok(permission_groups::Create::NameTaken) => group_answer(permission_groups::Change::NameTaken),
        Err(e) => db_error("groups.create", e),
    }
}

#[derive(Deserialize)]
struct GroupChange {
    name: Option<String>,
    active: Option<bool>,
}

#[put("/permission-groups/{id}")]
async fn update_group(
    state: web::Data<AppState>,
    me: Me,
    path: web::Path<i64>,
    body: web::Json<GroupChange>,
) -> HttpResponse {
    if let Some(r) = refused(&me) {
        return r;
    }
    let input = body.into_inner();
    let name = match input.name.as_deref().map(clean_group_name).transpose() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let id = path.into_inner();
    match reach_guard(&state, &me, None, Some(id), None).await {
        Ok(None) => {}
        Ok(Some(r)) => return r,
        Err(e) => return db_error("groups.update", e),
    }
    match permission_groups::update(&state.pg, id, name.as_deref(), input.active).await {
        Ok(change) => {
            tracing::info!(stage = "groups.update", by = me.0.id, group_id = id, active = ?input.active, "permission group changed");
            group_answer(change)
        }
        Err(e) => db_error("groups.update", e),
    }
}

#[delete("/permission-groups/{id}")]
async fn delete_group(state: web::Data<AppState>, me: Me, path: web::Path<i64>) -> HttpResponse {
    if let Some(r) = refused(&me) {
        return r;
    }
    let id = path.into_inner();
    match reach_guard(&state, &me, None, Some(id), None).await {
        Ok(None) => {}
        Ok(Some(r)) => return r,
        Err(e) => return db_error("groups.delete", e),
    }
    match permission_groups::delete(&state.pg, id).await {
        Ok(change) => {
            tracing::info!(
                stage = "groups.delete",
                by = me.0.id,
                group_id = id,
                "permission group delete"
            );
            group_answer(change)
        }
        Err(e) => db_error("groups.delete", e),
    }
}

#[derive(Deserialize)]
struct RightInput {
    granted: bool,
}

/// Phân quyền: one checkbox. Saved at once, as on Vpage; a session sees it within SESSION_CACHE_FOR.
#[put("/permission-groups/{id}/rights/{key}")]
async fn set_right(
    state: web::Data<AppState>,
    me: Me,
    path: web::Path<(i64, String)>,
    body: web::Json<RightInput>,
) -> HttpResponse {
    if let Some(r) = refused(&me) {
        return r;
    }
    let (id, key) = path.into_inner();
    if !permission_groups::is_right(&key) {
        return invalid("Không có quyền này.");
    }
    let granted = body.granted;
    // Nobody but a director gives a right they do not have themselves (to their own group, or to another they are
    // then moved to).
    if granted && me.0.role != Role::Director && !me.0.can(&key) {
        return HttpResponse::Forbidden().json(serde_json::json!({
            "error": "no right",
            "message": "Bạn chỉ cấp được những quyền mà chính bạn đang có.",
        }));
    }
    // Taking a right away too: a group stronger than oneself is not narrowed until its accounts are within reach.
    match reach_guard(&state, &me, None, Some(id), None).await {
        Ok(None) => {}
        Ok(Some(r)) => return r,
        Err(e) => return db_error("groups.right", e),
    }
    match permission_groups::set_right(&state.pg, id, &key, granted).await {
        Ok(change) => {
            tracing::info!(stage = "groups.right", by = me.0.id, group_id = id, right = %key, granted, "right changed");
            group_answer(change)
        }
        Err(e) => db_error("groups.right", e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_access_is_every_page_or_some_connected_ones() {
        let connected = vec!["oa-1".to_string(), "oa-2".to_string()];
        let ask = |all: bool, channels: &[&str]| {
            parse_page_access(
                &PageAccessDto {
                    all,
                    channels: channels.iter().map(|c| c.to_string()).collect(),
                },
                &connected,
            )
        };
        // Every page: the list does not matter.
        assert_eq!(ask(true, &["oa-9"]), Ok((true, vec![])));
        assert_eq!(ask(false, &["oa-2", " oa-2 "]), Ok((false, vec!["oa-2".to_string()])));
        assert!(ask(false, &[]).is_err(), "at least one page");
        assert!(ask(false, &["oa-9"]).is_err(), "only connected pages");
    }
}
