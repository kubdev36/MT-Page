//! Channel adapters (ADR-030). Each platform says how a reply is split into messages, how one is sent, and, when it
//! has no idempotency key, how a message whose answer was lost is found again. The sender (`sender.rs`) does the rest
//! the same way for every platform: claims, retries, checks, and what the agent reads.

pub mod facebook;
pub mod mock;
mod registry;
pub mod zalo_oa;

use std::{fmt, future::Future, sync::Arc, time::Duration};

use chrono::{DateTime, Utc};
use contracts::AttachmentDto;
use database::outbound::OutboundJob;

pub use registry::Registry;

#[derive(Debug, PartialEq)]
pub enum SendError {
    /// Surely not sent: try again after the backoff.
    NotSent(String),
    /// Surely not sent: the page is at its request limit. Not counted as an attempt.
    Limited(Duration),
    /// The platform refused it: the same request cannot succeed. The reason is for the agent.
    Refused(String),
    /// It may or may not have reached the customer.
    Unknown(String),
    /// Surely not sent: the platform no longer takes the page's token. Fixed by connecting the page again.
    TokenInvalid(String),
}

#[derive(Debug, PartialEq)]
pub enum Found {
    Yes(String),
    No,
    /// Several new messages look like it.
    Ambiguous,
    /// A new photo, file or sticker of the page is there, but the history cannot tell it from one sent from the
    /// platform's own app at the same time: only the kind can be compared. Left to the agent, never taken as sent.
    Unsure,
}

/// What the sender does when the answer to a request is lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// The platform keeps one copy of the requests with the same key: send again.
    Keyed,
    /// No such key: look for the message on the platform, never send it blindly again (ADR-012).
    LookedUp,
}

/// One platform. Part `n` of a reply is its `n`-th platform message, counted from 0.
pub trait Channel: Sync {
    /// What [`Channel::prepare`] hands to [`Channel::send`]: uploads, mostly.
    type Ready: Send;

    /// Name of the platform in what the agent reads.
    fn name(&self) -> &'static str;

    fn delivery(&self) -> Delivery;

    /// Platform messages the reply takes, at least 1.
    fn parts(&self, content: &str, attachments: &[AttachmentDto]) -> usize;

    /// Everything that can fail before the customer may get anything: checks, uploads, the request limit.
    fn prepare(&self, job: &OutboundJob, part: usize) -> impl Future<Output = Result<Self::Ready, SendError>> + Send;

    /// Sends the part, returns the platform's id of the message. `key`: the idempotency key, for [`Delivery::Keyed`].
    fn send(
        &self,
        job: &OutboundJob,
        part: usize,
        ready: Self::Ready,
        key: &str,
    ) -> impl Future<Output = Result<String, SendError>> + Send;

    /// [`Delivery::LookedUp`]: whether the part reached the customer since `since`.
    fn find_sent(
        &self,
        _job: &OutboundJob,
        _part: usize,
        _since: DateTime<Utc>,
    ) -> impl Future<Output = Result<Found, SendError>> + Send {
        std::future::ready(Err(SendError::NotSent(format!(
            "{} không tra được tin đã gửi",
            self.name()
        ))))
    }

    /// The reason stored when the attempts are used up.
    fn gave_up(&self, attempts: i32, reason: &str) -> String {
        format!("đã thử {attempts} lần: {reason}")
    }
}

/// The adapter of one page, as [`Registry::adapter`] chooses it.
pub enum Adapter {
    Mock(Arc<mock::MockChannel>),
    ZaloOa(zalo_oa::ZaloChannel),
    Facebook(facebook::FacebookChannel),
}

impl Adapter {
    pub fn platform(&self) -> &'static str {
        match self {
            Adapter::Mock(_) => "mock",
            Adapter::ZaloOa(_) => "zalo_oa",
            Adapter::Facebook(_) => "facebook",
        }
    }
}

/// An access token. Never printed.
#[derive(Clone, PartialEq)]
pub struct Token(String);

impl Token {
    pub fn new(token: impl Into<String>) -> Self {
        Self(token.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(..)")
    }
}
