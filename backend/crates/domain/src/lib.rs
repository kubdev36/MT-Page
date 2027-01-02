//! Business rules without IO. The persistence rules (unread +1 unless already read, last message only
//! moves forward by (sent_at, external id)) must stay atomic in SQL, so they live in `database::ingest`.

pub mod contacts;
pub mod validation;

pub use contacts::{clean_customer, find_emails, find_phones};
pub use validation::{
    MAX_ATTACHMENTS, MAX_CONTENT_CHARS, MAX_FUTURE_SKEW_MINUTES, MAX_ID_LEN, MAX_RECEIPT_IDS, MAX_REPLY_CHARS,
    ahead_of_us, clean_extras, clean_file_name, clean_label, clean_note, clean_quick_message, far_ahead, label_name,
    validate_attachment, validate_inbound, validate_message, validate_receipt, validate_receipt_ids, validate_reply,
};
