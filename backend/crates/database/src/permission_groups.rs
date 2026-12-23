//! Permission groups (Cài đặt > Nhân viên > Nhóm quyền). Two built-in groups that cannot be changed
//! ('director', 'agent') and the ones the director makes ('custom').

use sqlx::PgPool;

use crate::errors::sqlstate;

/// The rights a group can be given in the Phân quyền tab: (section, key, label).
pub const RIGHTS: &[(&str, &str, &str)] = &[
    ("Quản lý hội thoại", "conversation.reply", "Trả lời khách hàng"),
    ("Quản lý hội thoại", "conversation.labels", "Gắn/gỡ nhãn hội thoại"),
    ("Quản lý hội thoại", "conversation.notes", "Thêm/xóa ghi chú"),
    ("Quản lý hội thoại", "customer.edit", "Sửa thông tin khách hàng"),
    (
        "Quản lý hội thoại",
        "conversation.all",
        "Xem tất cả hội thoại khi bật chia hội thoại",
    ),
    (
        "Quản lý hội thoại",
        "conversation.assign",
        "Chia và chuyển hội thoại cho nhân viên",
    ),
    ("Cài đặt", "settings.labels", "Cài đặt nhãn hội thoại"),
    ("Cài đặt", "settings.quick", "Cài đặt tin nhắn nhanh"),
    ("Cài đặt", "settings.assignment", "Cài đặt chia hội thoại"),
    ("Nhân viên", STAFF_MANAGE, "Quản lý nhân viên, nhóm quyền và phân quyền"),
    (
        "Nhân viên",
        crate::login_history::RIGHT,
        "Xem lịch sử đăng nhập/đăng xuất",
    ),
    ("Báo cáo", crate::label_report::RIGHT, "Xem báo cáo nhãn hội thoại"),
    ("Báo cáo", crate::staff_report::RIGHT, "Xem báo cáo nhân viên"),
];

/// The staff page (staff, groups, rights). The 'director' group always has it, so that someone can always get in.
pub const STAFF_MANAGE: &str = "staff.manage";

pub fn is_right(key: &str) -> bool {
    RIGHTS.iter().any(|(_, k, _)| *k == key)
}

/// What a group may do: its stored rights that are still in [`RIGHTS`], and STAFF_MANAGE for 'director' always.
pub fn rights_of(kind: &str, stored: Vec<String>) -> Vec<String> {
    let mut rights: Vec<String> = stored.into_iter().filter(|k| is_right(k)).collect();
    if kind == "director" && !rights.iter().any(|k| k == STAFF_MANAGE) {
        rights.push(STAFF_MANAGE.to_string());
    }
    rights
}

pub struct GroupRow {
    pub id: i64,
    pub name: String,
    /// 'director', 'agent' or 'custom'.
    pub kind: String,
    pub active: bool,
    pub staff_count: i64,
    /// Stored rights; see [`rights_of`] for what the group may do.
    pub rights: Vec<String>,
}

/// Built-in first, then by creation.
pub async fn list(pool: &PgPool) -> Result<Vec<GroupRow>, sqlx::Error> {
    sqlx::query_as!(
        GroupRow,
        r#"SELECT g.id, g.name, g.kind, g.active, (SELECT count(*) FROM staff s WHERE s.group_id = g.id) AS "staff_count!",
                  ARRAY(SELECT r."right" FROM permission_group_rights r WHERE r.group_id = g.id ORDER BY 1) AS "rights!"
           FROM permission_groups g
           ORDER BY g.kind = 'custom', g.created_at, g.id"#
    )
    .fetch_all(pool)
    .await
}

pub enum Create {
    Created(i64),
    NameTaken,
}

/// `name` already trimmed.
/// A new group has no rights: the director ticks them in Phân quyền.
pub async fn create(pool: &PgPool, name: &str) -> Result<Create, sqlx::Error> {
    match sqlx::query_scalar!("INSERT INTO permission_groups (name) VALUES ($1) RETURNING id", name)
        .fetch_one(pool)
        .await
    {
        Ok(id) => Ok(Create::Created(id)),
        Err(e) if sqlstate(&e).as_deref() == Some("23505") => Ok(Create::NameTaken),
        Err(e) => Err(e),
    }
}

pub enum Change {
    Done,
    NotFound,
    /// The two built-in groups cannot be renamed, stopped or deleted.
    BuiltIn,
    NameTaken,
    /// Delete only: someone is still in it.
    InUse,
    /// The 'director' group cannot lose STAFF_MANAGE.
    Kept,
}

async fn kind(pool: &PgPool, id: i64) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar!("SELECT kind FROM permission_groups WHERE id = $1", id)
        .fetch_optional(pool)
        .await
}

/// `name` already trimmed.
pub async fn update(pool: &PgPool, id: i64, name: Option<&str>, active: Option<bool>) -> Result<Change, sqlx::Error> {
    match kind(pool, id).await?.as_deref() {
        None => return Ok(Change::NotFound),
        Some("custom") => {}
        Some(_) => return Ok(Change::BuiltIn),
    }
    let done = sqlx::query!(
        "UPDATE permission_groups SET name = coalesce($2, name), active = coalesce($3, active) WHERE id = $1 AND kind = 'custom'",
        id,
        name,
        active,
    )
    .execute(pool)
    .await;
    match done {
        Ok(r) if r.rows_affected() == 1 => Ok(Change::Done),
        Ok(_) => Ok(Change::NotFound),
        Err(e) if sqlstate(&e).as_deref() == Some("23505") => Ok(Change::NameTaken),
        Err(e) => Err(e),
    }
}

pub async fn delete(pool: &PgPool, id: i64) -> Result<Change, sqlx::Error> {
    match kind(pool, id).await?.as_deref() {
        None => return Ok(Change::NotFound),
        Some("custom") => {}
        Some(_) => return Ok(Change::BuiltIn),
    }
    match sqlx::query!("DELETE FROM permission_groups WHERE id = $1 AND kind = 'custom'", id)
        .execute(pool)
        .await
    {
        Ok(r) if r.rows_affected() == 1 => Ok(Change::Done),
        Ok(_) => Ok(Change::NotFound),
        // staff.group_id still points at it.
        Err(e) if sqlstate(&e).as_deref() == Some("23503") => Ok(Change::InUse),
        Err(e) => Err(e),
    }
}

/// Gives or takes one right from a group, built-in or not. `key` already checked with [`is_right`].
pub async fn set_right(pool: &PgPool, id: i64, key: &str, granted: bool) -> Result<Change, sqlx::Error> {
    match kind(pool, id).await?.as_deref() {
        None => return Ok(Change::NotFound),
        Some("director") if key == STAFF_MANAGE => return Ok(if granted { Change::Done } else { Change::Kept }),
        _ => {}
    }
    if granted {
        sqlx::query!(
            r#"INSERT INTO permission_group_rights (group_id, "right") VALUES ($1, $2) ON CONFLICT DO NOTHING"#,
            id,
            key,
        )
        .execute(pool)
        .await?;
    } else {
        sqlx::query!(
            r#"DELETE FROM permission_group_rights WHERE group_id = $1 AND "right" = $2"#,
            id,
            key
        )
        .execute(pool)
        .await?;
    }
    Ok(Change::Done)
}
