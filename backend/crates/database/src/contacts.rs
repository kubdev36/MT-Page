//! Thông tin khách hàng: the phones and emails customers write, taken as they are stored, and the details a staff
//! member types in (`PUT /conversations/{id}/customer`).

use chrono::{DateTime, Utc};
use contracts::{CustomerDto, CustomerInput, CustomerPhoneDto, MessageEnvelope, RealtimeEvent};
use sqlx::{PgPool, Postgres, Transaction};

use crate::labels::insert_event;

/// In the transaction that stores the messages, before the conversations are read back for their events (which then
/// carry the new phone): every phone a customer wrote goes to `customer_phones`; the last one of the newest message
/// becomes the customer's phone, and the same for the email, unless a staff member typed one, or the customer
/// already wrote a newer one (a message arriving late).
pub(crate) async fn note(
    tx: &mut Transaction<'_, Postgres>,
    stored: &[(i64, &MessageEnvelope)],
) -> Result<(), sqlx::Error> {
    let mut p = Found::default();
    let mut e = Found::default();
    for &(id, env) in stored {
        for (pos, phone) in domain::find_phones(&env.content).into_iter().enumerate() {
            p.push(id, env, phone, pos);
        }
        for (pos, email) in domain::find_emails(&env.content).into_iter().enumerate() {
            e.push(id, env, email, pos);
        }
    }
    if !p.message.is_empty() {
        sqlx::query!(
            "WITH found AS (
                 SELECT cu.id AS customer_id, t.message_id, t.value, t.sent_at, t.pos
                 FROM UNNEST($1::int8[], $2::text[], $3::text[], $4::text[], $5::timestamptz[], $6::int4[])
                     AS t(message_id, channel_id, sender, value, sent_at, pos)
                 JOIN customers cu ON cu.channel_id = t.channel_id AND cu.external_customer_id = t.sender
             ), seen AS (
                 INSERT INTO customer_phones (customer_id, phone, first_message_id, first_seen_at)
                 SELECT DISTINCT ON (customer_id, value) customer_id, value, message_id, sent_at
                 FROM found ORDER BY customer_id, value, sent_at, message_id
                 ON CONFLICT (customer_id, phone) DO UPDATE
                     SET first_message_id = EXCLUDED.first_message_id, first_seen_at = EXCLUDED.first_seen_at
                     WHERE EXCLUDED.first_seen_at < customer_phones.first_seen_at
             )
             UPDATE customers cu SET phone = l.value, phone_at = l.sent_at, updated_at = now()
             FROM (SELECT DISTINCT ON (customer_id) customer_id, value, sent_at
                   FROM found ORDER BY customer_id, sent_at DESC, message_id DESC, pos DESC) l
             WHERE cu.id = l.customer_id AND NOT cu.phone_by_staff
               AND (cu.phone_at IS NULL OR l.sent_at >= cu.phone_at)",
            &p.message,
            &p.channel as &[&str],
            &p.sender as &[&str],
            &p.value,
            &p.sent_at,
            &p.pos,
        )
        .execute(&mut **tx)
        .await?;
    }
    if !e.message.is_empty() {
        sqlx::query!(
            "UPDATE customers cu SET email = l.value, email_at = l.sent_at, updated_at = now()
             FROM (SELECT DISTINCT ON (cu.id) cu.id AS customer_id, t.value, t.sent_at
                   FROM UNNEST($1::int8[], $2::text[], $3::text[], $4::text[], $5::timestamptz[], $6::int4[])
                       AS t(message_id, channel_id, sender, value, sent_at, pos)
                   JOIN customers cu ON cu.channel_id = t.channel_id AND cu.external_customer_id = t.sender
                   ORDER BY cu.id, t.sent_at DESC, t.message_id DESC, t.pos DESC) l
             WHERE cu.id = l.customer_id AND NOT cu.email_by_staff
               AND (cu.email_at IS NULL OR l.sent_at >= cu.email_at)",
            &e.message,
            &e.channel as &[&str],
            &e.sender as &[&str],
            &e.value,
            &e.sent_at,
            &e.pos,
        )
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Columns for UNNEST: one row per phone (or email) found.
#[derive(Default)]
struct Found<'a> {
    message: Vec<i64>,
    channel: Vec<&'a str>,
    sender: Vec<&'a str>,
    value: Vec<String>,
    sent_at: Vec<DateTime<Utc>>,
    pos: Vec<i32>,
}

impl<'a> Found<'a> {
    fn push(&mut self, message_id: i64, env: &'a MessageEnvelope, value: String, pos: usize) {
        self.message.push(message_id);
        self.channel.push(&env.channel_id);
        self.sender.push(&env.external_customer_id);
        self.value.push(value);
        self.sent_at.push(env.sent_at);
        self.pos.push(i32::try_from(pos).unwrap_or(i32::MAX));
    }
}

/// The customer of a conversation in `channels`; `None` = no such conversation there.
pub async fn get(pool: &PgPool, channels: &[String], conversation_id: i64) -> Result<Option<CustomerDto>, sqlx::Error> {
    let Some(row) = sqlx::query!(
        r#"SELECT cu.id, cu.channel_id, cu.external_customer_id, cu.name, cu.phone, cu.phone_by_staff,
                  cu.email, cu.email_by_staff, cu.address, cu.created_at
           FROM conversations c JOIN customers cu ON cu.id = c.customer_id
           WHERE c.id = $1 AND c.channel_id = ANY($2)"#,
        conversation_id,
        channels,
    )
    .fetch_optional(pool)
    .await?
    else {
        return Ok(None);
    };
    let phones = sqlx::query_as!(
        CustomerPhoneDto,
        "SELECT phone, first_seen_at FROM customer_phones WHERE customer_id = $1 ORDER BY first_seen_at DESC LIMIT 20",
        row.id,
    )
    .fetch_all(pool)
    .await?;
    Ok(Some(CustomerDto {
        id: row.id,
        channel_id: row.channel_id,
        external_customer_id: row.external_customer_id,
        name: row.name,
        phone: row.phone,
        phone_by_staff: row.phone_by_staff,
        email: row.email,
        email_by_staff: row.email_by_staff,
        address: row.address,
        phones,
        created_at: row.created_at,
    }))
}

/// A staff member's details, cleaned (`domain::clean_customer`): only the fields sent change, so a phone the customer
/// wrote while the form was open stays; a sent empty one is cleared. A phone or email counts as typed by staff only
/// when it changes; cleared, the customer's next one is taken again. Each
/// conversation of the customer gets a `customer.updated` event. `None` = no such conversation in `channels`.
pub async fn update(
    pool: &PgPool,
    channels: &[String],
    conversation_id: i64,
    input: &CustomerInput,
) -> Result<Option<CustomerDto>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let Some(customer) = sqlx::query!(
        r#"UPDATE customers cu SET
               name = CASE WHEN $7 THEN $3 ELSE cu.name END,
               phone_by_staff = CASE WHEN NOT $8 THEN cu.phone_by_staff
                                     WHEN $4::text IS NULL THEN false
                                     WHEN $4 IS DISTINCT FROM cu.phone THEN true ELSE cu.phone_by_staff END,
               phone = CASE WHEN $8 THEN $4 ELSE cu.phone END,
               phone_at = CASE WHEN $8 AND $4::text IS NULL THEN NULL ELSE cu.phone_at END,
               email_by_staff = CASE WHEN NOT $9 THEN cu.email_by_staff
                                     WHEN $5::text IS NULL THEN false
                                     WHEN $5 IS DISTINCT FROM cu.email THEN true ELSE cu.email_by_staff END,
               email = CASE WHEN $9 THEN $5 ELSE cu.email END,
               email_at = CASE WHEN $9 AND $5::text IS NULL THEN NULL ELSE cu.email_at END,
               address = CASE WHEN $10 THEN $6 ELSE cu.address END,
               updated_at = now()
           FROM conversations c
           WHERE c.id = $1 AND c.channel_id = ANY($2) AND cu.id = c.customer_id
           RETURNING cu.id, cu.updated_at"#,
        conversation_id,
        channels,
        input.name.clone().flatten(),
        input.phone.clone().flatten(),
        input.email.clone().flatten(),
        input.address.clone().flatten(),
        input.name.is_some(),
        input.phone.is_some(),
        input.email.is_some(),
        input.address.is_some(),
    )
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(None);
    };
    let conversations = select_conversations!(" WHERE c.customer_id = $1", customer.id)
        .fetch_all(&mut *tx)
        .await?;
    let stamp = customer.updated_at.timestamp_micros();
    for row in conversations {
        let conversation = contracts::ConversationDto::from(row);
        let id = conversation.id;
        let event_id = format!("customer.updated:{id}:{stamp}");
        let event = RealtimeEvent::CustomerUpdated {
            event_id: event_id.clone(),
            channel_id: conversation.channel_id.clone(),
            conversation,
        };
        insert_event(&mut tx, &event_id, "customer.updated", id, &event).await?;
    }
    tx.commit().await?;
    get(pool, channels, conversation_id).await
}

/// A customer whose name the platform has not been asked for yet.
#[derive(Debug, Clone, PartialEq)]
pub struct Unnamed {
    pub id: i64,
    pub channel_id: String,
    pub external_customer_id: String,
}

/// Of the pages `channels`, customers without a name that the platform was never asked about, newest first: the
/// ones staff are looking at.
pub async fn unnamed(pool: &PgPool, channels: &[String], limit: i64) -> Result<Vec<Unnamed>, sqlx::Error> {
    sqlx::query_as!(
        Unnamed,
        "SELECT id, channel_id, external_customer_id FROM customers
         WHERE channel_id = ANY($1) AND name IS NULL AND profile_checked_at IS NULL
         ORDER BY id DESC LIMIT $2",
        channels,
        limit,
    )
    .fetch_all(pool)
    .await
}

/// The platform was asked about the customer: `name` is what it said, `None` if it had none. The name is taken only
/// while the customer still has none, so a name a staff member typed is never replaced; the customer is not asked
/// about again. Returns whether the name was taken; its conversations then get a `customer.updated` event.
pub async fn platform_name(pool: &PgPool, customer_id: i64, name: Option<&str>) -> Result<bool, sqlx::Error> {
    let name = name
        .map(|n| {
            n.trim()
                .chars()
                .take(domain::contacts::MAX_CUSTOMER_NAME_CHARS)
                .collect::<String>()
        })
        .filter(|n| !n.is_empty());
    let mut tx = pool.begin().await?;
    let named = sqlx::query_scalar!(
        "UPDATE customers SET name = $2, profile_checked_at = now(), updated_at = now()
         WHERE id = $1 AND name IS NULL AND $2::text IS NOT NULL
         RETURNING updated_at",
        customer_id,
        name,
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(updated_at) = named else {
        sqlx::query!(
            "UPDATE customers SET profile_checked_at = now() WHERE id = $1",
            customer_id
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(false);
    };
    let conversations = select_conversations!(" WHERE c.customer_id = $1", customer_id)
        .fetch_all(&mut *tx)
        .await?;
    let stamp = updated_at.timestamp_micros();
    for row in conversations {
        let conversation = contracts::ConversationDto::from(row);
        let id = conversation.id;
        let event_id = format!("customer.updated:{id}:{stamp}");
        let event = RealtimeEvent::CustomerUpdated {
            event_id: event_id.clone(),
            channel_id: conversation.channel_id.clone(),
            conversation,
        };
        insert_event(&mut tx, &event_id, "customer.updated", id, &event).await?;
    }
    tx.commit().await?;
    Ok(true)
}
