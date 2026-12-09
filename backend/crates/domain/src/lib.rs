//! Business rules without IO.
//!
//! POC scope: inbound message and agent reply validation. The persistence rules ("unread +1 unless already read",
//! "last message only moves forward by (sent_at, external id)") must stay atomic in SQL, so they live
//! in `database::ingest`; they are documented here so batch mode (M3) reuses the same definition.

pub mod validation;

pub use validation::{MAX_CONTENT_CHARS, MAX_FUTURE_SKEW_MINUTES, MAX_ID_LEN, MAX_REPLY_CHARS, validate_inbound, validate_reply};
