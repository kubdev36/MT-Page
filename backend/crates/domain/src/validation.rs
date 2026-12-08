use chrono::{DateTime, Utc};
use contracts::MockWebhookRequest;

pub const MAX_ID_LEN: usize = 128;
pub const MAX_CONTENT_CHARS: usize = 4000;
/// Tolerate small clock differences between platform and server, reject anything further ahead.
pub const MAX_FUTURE_SKEW_MINUTES: i64 = 5;

/// Validate an inbound message. `Err` is a human-readable reason (returned as HTTP 400).
pub fn validate_inbound(input: &MockWebhookRequest, now: DateTime<Utc>) -> Result<(), String> {
    if input.platform != "mock" {
        return Err(format!("platform must be 'mock', got '{}'", input.platform));
    }
    for (name, value) in [
        ("channelId", &input.channel_id),
        ("messageId", &input.message_id),
        ("senderId", &input.sender_id),
        ("conversationId", &input.conversation_id),
    ] {
        if value.trim().is_empty() {
            return Err(format!("{name} must not be empty"));
        }
        if value.len() > MAX_ID_LEN {
            return Err(format!("{name} longer than {MAX_ID_LEN} bytes"));
        }
        if value.chars().any(char::is_control) {
            return Err(format!("{name} contains control characters"));
        }
    }
    if input.content.trim().is_empty() {
        return Err("content must not be empty".to_string());
    }
    if input.content.chars().count() > MAX_CONTENT_CHARS {
        return Err(format!("content longer than {MAX_CONTENT_CHARS} characters"));
    }
    if input.sent_at > now + chrono::Duration::minutes(MAX_FUTURE_SKEW_MINUTES) {
        return Err(format!("sentAt is more than {MAX_FUTURE_SKEW_MINUTES} minutes in the future"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> MockWebhookRequest {
        MockWebhookRequest {
            platform: "mock".into(),
            channel_id: "oa-test-001".into(),
            message_id: "msg-1".into(),
            sender_id: "customer-1".into(),
            conversation_id: "conv-1".into(),
            content: "Shop ơi".into(),
            sent_at: Utc::now(),
        }
    }

    #[test]
    fn valid_sample_passes() {
        assert!(validate_inbound(&sample(), Utc::now()).is_ok());
    }

    #[test]
    fn rejects_empty_id_future_time_and_long_content() {
        let mut a = sample();
        a.message_id = " ".into();
        assert!(validate_inbound(&a, Utc::now()).is_err());

        let mut b = sample();
        b.sent_at = Utc::now() + chrono::Duration::hours(1);
        assert!(validate_inbound(&b, Utc::now()).is_err());

        let mut c = sample();
        c.content = "x".repeat(MAX_CONTENT_CHARS + 1);
        assert!(validate_inbound(&c, Utc::now()).is_err());

        let mut d = sample();
        d.platform = "zalo".into();
        assert!(validate_inbound(&d, Utc::now()).is_err());
    }
}
