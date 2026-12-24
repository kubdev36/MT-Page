//! Chia hội thoại (conversation assignment), like Vpage: the settings, who sees which conversations, the
//! automatic split and assigning by hand.
//!
//! The split runs in the worker ([`sweep`]) every few seconds, one configuration at a time under an advisory lock,
//! so several workers never split the same configuration at once. Every change of a conversation's owner goes
//! through [`apply`], which refuses it when the conversation changed hands since it was read
//! (`assignment_version`): a manager and the split can never both win.

use chrono::{DateTime, FixedOffset, TimeZone, Timelike, Utc};

/// Sees every conversation while the split is on (Phân quyền).
pub const VIEW_ALL: &str = "conversation.all";
/// Gives any conversation it sees to anyone.
pub const ASSIGN: &str = "conversation.assign";
/// Cài đặt > Chia hội thoại.
pub const SETTINGS: &str = "settings.assignment";

pub const MODES: [&str; 4] = ["staff", "team", "shift", "manual"];
/// A customer who wrote longer ago than this is not split automatically (Vpage looks at the last 7 days).
const WAITING_DAYS: i32 = 7;
/// Conversations handled per configuration and sweep; the next sweep takes the rest.
const SWEEP_LIMIT: i64 = 200;
/// The inbox reports every 20 s; it counts as open this long after its last report.
const ONLINE_FOR_SECS: f64 = 60.0;
/// Advisory lock namespace of a configuration's split.
const LOCK_SPACE: i32 = 0x4153; // "AS"
/// Reasons that count toward a share (the ratios).
const SHARE_REASONS: &[&str] = &["auto", "returning", "reclaim"];

pub(crate) fn vietnam() -> FixedOffset {
    FixedOffset::east_opt(7 * 3600).expect("valid offset")
}

/// Minutes after midnight, Vietnam time.
pub fn minute_of_day(now: DateTime<Utc>) -> i32 {
    let t = now.with_timezone(&vietnam());
    (t.hour() * 60 + t.minute()) as i32
}

/// `from > to` wraps past midnight, as the login hours do.
pub fn in_window(now: DateTime<Utc>, from: i16, to: i16) -> bool {
    let (m, from, to) = (minute_of_day(now), i32::from(from), i32::from(to));
    if from < to {
        m >= from && m < to
    } else {
        m >= from || m < to
    }
}

/// Shares start again every day (Vietnam time).
pub fn day_start(now: DateTime<Utc>) -> DateTime<Utc> {
    let local = now
        .with_timezone(&vietnam())
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .expect("midnight");
    vietnam()
        .from_local_datetime(&local)
        .single()
        .map_or(now, |t| t.with_timezone(&Utc))
}

// ---------------------------------------------------------------------------------------------------------

mod owner;
mod presence;
mod settings;
mod stats;
mod sweep;
#[cfg(test)]
mod tests;
mod visibility;

pub use owner::*;
pub use presence::*;
pub use settings::*;
pub use stats::*;
pub use sweep::*;
pub use visibility::*;

use owner::{Applied, apply};
use sweep::{pages_of, works_on};
