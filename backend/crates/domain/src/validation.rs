use std::collections::HashSet;

use chrono::{DateTime, Utc};
use contracts::{
    AttachmentKind, InboundAttachment, LabelInput, MockReceiptRequest, MockWebhookRequest, NoteInput,
    QuickMessageInput, SendReplyRequest,
};

pub const MAX_ID_LEN: usize = 128;
pub const MAX_CONTENT_CHARS: usize = 4000;
/// Tolerated clock skew between platform and server.
pub const MAX_FUTURE_SKEW_MINUTES: i64 = 5;
pub const MAX_ATTACHMENTS: usize = 10;
pub const MAX_URL_LEN: usize = 2048;
pub const MAX_RECEIPT_IDS: usize = 200;
pub const MAX_LABEL_NAME_CHARS: usize = 50;
pub const MAX_LABEL_POSITION: i32 = 100_000;
/// The longest label shortcut, typed after Ctrl + Alt (Vpage: "ntva").
pub const MAX_LABEL_CODE: usize = 10;
pub const MAX_QUICK_TITLE_CHARS: usize = 100;
pub const MAX_QUICK_CHILDREN: usize = 10;

/// `Err` is a human-readable reason, returned as HTTP 400.
pub fn validate_inbound(input: &MockWebhookRequest, now: DateTime<Utc>) -> Result<(), String> {
    if input.platform != "mock" {
        return Err(format!("platform must be 'mock', got '{}'", input.platform));
    }
    validate_message(input, now)
}

/// The same rules for a message of any platform, once its webhook was read into this shape (ADR-030).
pub fn validate_message(input: &MockWebhookRequest, now: DateTime<Utc>) -> Result<(), String> {
    let ids = [
        ("channelId", &input.channel_id),
        ("messageId", &input.message_id),
        ("senderId", &input.sender_id),
        ("conversationId", &input.conversation_id),
    ];
    for (name, value) in ids
        .into_iter()
        .chain(input.quote_message_id.iter().map(|id| ("quoteMessageId", id)))
    {
        validate_id(name, value)?;
    }
    if input.content.trim().is_empty() && input.attachments.is_empty() {
        return Err("content must not be empty without an attachment".to_string());
    }
    if input.attachments.len() > MAX_ATTACHMENTS {
        return Err(format!("more than {MAX_ATTACHMENTS} attachments"));
    }
    input.attachments.iter().try_for_each(validate_attachment)?;
    if input.content.chars().count() > MAX_CONTENT_CHARS {
        return Err(format!("content longer than {MAX_CONTENT_CHARS} characters"));
    }
    validate_time("sentAt", input.sent_at, now)
}

/// `Err` is a human-readable reason, returned as HTTP 400.
pub fn validate_receipt(input: &MockReceiptRequest, now: DateTime<Utc>) -> Result<(), String> {
    if input.platform != "mock" {
        return Err(format!("platform must be 'mock', got '{}'", input.platform));
    }
    validate_receipt_ids(input, now)
}

/// The same rules for a receipt of any platform (ADR-030).
pub fn validate_receipt_ids(input: &MockReceiptRequest, now: DateTime<Utc>) -> Result<(), String> {
    validate_id("channelId", &input.channel_id)?;
    validate_id("conversationId", &input.conversation_id)?;
    if input.message_ids.is_empty() || input.message_ids.len() > MAX_RECEIPT_IDS {
        return Err(format!("messageIds must have 1 to {MAX_RECEIPT_IDS} ids"));
    }
    input
        .message_ids
        .iter()
        .try_for_each(|id| validate_id("messageIds", id))?;
    validate_time("at", input.at, now)
}

fn validate_id(name: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{name} must not be empty"));
    }
    if value.len() > MAX_ID_LEN {
        return Err(format!("{name} longer than {MAX_ID_LEN} bytes"));
    }
    if value.chars().any(char::is_control) {
        return Err(format!("{name} contains control characters"));
    }
    Ok(())
}

/// A platform's time ahead of ours, by however little: Some(now) = take ours. One of the two clocks is wrong, most
/// likely ours (a server whose clock drifted), and the event is real all the same: kept, not dropped, as a platform
/// answered 200 does not send it again. Every time ahead, not only past MAX_FUTURE_SKEW_MINUTES: kept as sent up to
/// that line and taken as ours past it, a message just past it would get a time before the one just before it, and
/// fall below what staff have read.
pub fn ahead_of_us(at: DateTime<Utc>, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    (at > now).then_some(now)
}

/// Far enough ahead (past MAX_FUTURE_SKEW_MINUTES) that a clock is wrong, not merely a little off: worth a warning.
pub fn far_ahead(at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    at > now + chrono::Duration::minutes(MAX_FUTURE_SKEW_MINUTES)
}

fn validate_time(name: &str, at: DateTime<Utc>, now: DateTime<Utc>) -> Result<(), String> {
    if at > now + chrono::Duration::minutes(MAX_FUTURE_SKEW_MINUTES) {
        return Err(format!(
            "{name} is more than {MAX_FUTURE_SKEW_MINUTES} minutes in the future"
        ));
    }
    Ok(())
}

/// One attachment of a customer's message: kind, url or coordinates. `Err` is a human-readable reason.
pub fn validate_attachment(a: &InboundAttachment) -> Result<(), String> {
    let described = matches!(a.kind, AttachmentKind::Link | AttachmentKind::Video);
    if !described && (a.description.is_some() || a.thumbnail.is_some()) {
        return Err("only a link or a video has a description and a thumbnail".to_string());
    }
    match (a.kind, &a.url, a.coordinates) {
        (AttachmentKind::Unsupported, ..) => Ok(()),
        (AttachmentKind::Location, None, Some(at)) => {
            if !(-90.0..=90.0).contains(&at.latitude) || !(-180.0..=180.0).contains(&at.longitude) {
                return Err("coordinates out of range".to_string());
            }
            Ok(())
        }
        (AttachmentKind::Location, ..) => Err("a location has coordinates and no url".to_string()),
        (_, Some(url), None) => validate_url(url),
        _ => Err("an attachment has a url, and coordinates only if it is a location".to_string()),
    }
}

/// Form only. Whether the host may be contacted is decided by the worker (`MEDIA_ALLOWED_HOSTS`): a refused
/// image must not make us refuse the customer's message.
fn validate_url(url: &str) -> Result<(), String> {
    let http = url.starts_with("http://") || url.starts_with("https://");
    if !http || url.len() > MAX_URL_LEN || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(format!(
            "attachment url must be http(s), at most {MAX_URL_LEN} bytes, without spaces"
        ));
    }
    Ok(())
}

/// Description (on one line) and address of the picture of a customer's link or video. They are extras: a bad one is
/// dropped or shortened, the message is kept.
pub fn clean_extras(description: Option<&str>, thumbnail: Option<String>) -> (Option<String>, Option<String>) {
    let text: String = description
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| !is_direction_mark(*c))
        .collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = text.chars().take(MAX_DESCRIPTION_CHARS).collect();
    (
        (!short.is_empty()).then_some(short),
        thumbnail.filter(|url| validate_url(url).is_ok()),
    )
}

const MAX_DESCRIPTION_CHARS: usize = 300;
const MAX_FILE_NAME_CHARS: usize = 150;

/// Invisible characters, some of which turn the text around them.
fn is_direction_mark(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

/// The sender's file name, safe to show and to save under: no path, no control characters, and no direction marks,
/// which can make "fdp.exe" read as "exe.pdf". Never fails: a bad name must not lose the customer's message.
pub fn clean_file_name(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let unsafe_char =
        |c: char| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') || is_direction_mark(c);
    let clean: String = name.chars().filter(|c| !unsafe_char(*c)).collect();
    let clean = clean.trim().trim_end_matches('.');
    let length = clean.chars().count();
    if clean.is_empty() {
        return "file".to_string();
    }
    if length <= MAX_FILE_NAME_CHARS {
        return clean.to_string();
    }
    // Shorten the middle: the end has the extension.
    let end: String = clean.chars().skip(length - 20).collect();
    clean.chars().take(MAX_FILE_NAME_CHARS - 21).collect::<String>() + "…" + &end
}

pub const MAX_REPLY_CHARS: usize = 2000;
/// Client message ids: 8..=64 of `[A-Za-z0-9_-]` (a UUID fits).
pub const CLIENT_ID_LEN: std::ops::RangeInclusive<usize> = 8..=64;

/// Also for the name of a group.
pub fn label_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    match name.chars().count() {
        0 => Err("name must not be empty".to_string()),
        n if n > MAX_LABEL_NAME_CHARS => Err(format!("name longer than {MAX_LABEL_NAME_CHARS} characters")),
        _ => Ok(name),
    }
}

/// In the form the database keeps: trimmed, upper case shortcut, lower case colours.
pub fn clean_label(label: LabelInput) -> Result<LabelInput, String> {
    let shortcut = label
        .shortcut
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty());
    // One key for Alt + key, or a code typed after Ctrl + Alt.
    let valid = |s: &str| match s.as_bytes() {
        [b'1'..=b'9' | b'A'..=b'Z'] => true,
        code => {
            (2..=MAX_LABEL_CODE).contains(&code.len())
                && code.iter().all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
        }
    };
    if shortcut.as_deref().is_some_and(|s| !valid(s)) {
        return Err(format!(
            "shortcut must be one key (1-9 or A-Z) or a code of 2 to {MAX_LABEL_CODE} letters and digits"
        ));
    }
    if label.position.is_some_and(|p| !(0..=MAX_LABEL_POSITION).contains(&p)) {
        return Err(format!("position must be 0 to {MAX_LABEL_POSITION}"));
    }
    Ok(LabelInput {
        name: label_name(&label.name)?.to_string(),
        shortcut,
        background: clean_color(&label.background)?,
        color: clean_color(&label.color)?,
        position: label.position,
        enabled: label.enabled,
        version: label.version,
    })
}

fn clean_color(c: &str) -> Result<String, String> {
    let hex = c
        .strip_prefix('#')
        .filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()));
    hex.map(|h| format!("#{}", h.to_ascii_lowercase()))
        .ok_or("colours must look like #1a2b3c".to_string())
}

/// With the colour in the form the database keeps.
pub fn clean_note(note: NoteInput) -> Result<NoteInput, String> {
    validate_client_id("clientNoteId", &note.client_note_id)?;
    validate_body(&note.content, &note.attachment_ids)?;
    let color = note.color.as_deref().map(clean_color).transpose()?;
    Ok(NoteInput { color, ..note })
}

fn validate_client_id(name: &str, id: &str) -> Result<(), String> {
    if !CLIENT_ID_LEN.contains(&id.len()) || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(format!("{name} must be 8-64 characters of A-Z, a-z, 0-9, '-' or '_'"));
    }
    Ok(())
}

/// Of a reply or a note.
fn validate_body(content: &str, attachment_ids: &[String]) -> Result<(), String> {
    if content.trim().is_empty() && attachment_ids.is_empty() {
        return Err("content must not be empty without an attachment".to_string());
    }
    if attachment_ids.len() > MAX_ATTACHMENTS {
        return Err(format!("more than {MAX_ATTACHMENTS} attachments"));
    }
    if attachment_ids.iter().collect::<HashSet<_>>().len() != attachment_ids.len() {
        return Err("attachmentIds must be distinct".to_string());
    }
    if content.chars().count() > MAX_REPLY_CHARS {
        return Err(format!("content longer than {MAX_REPLY_CHARS} characters"));
    }
    Ok(())
}

/// In the form the database keeps: trimmed, the shortcut in lower case without its "/", lower case colours, no empty category.
pub fn clean_quick_message(m: QuickMessageInput) -> Result<QuickMessageInput, String> {
    let shortcut = m
        .shortcut
        .map(|s| s.trim().trim_start_matches('/').to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    if shortcut
        .as_deref()
        .is_some_and(|s| s.len() > 20 || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
    {
        return Err("shortcut must be 1-20 characters of a-z, 0-9, '_' or '-'".to_string());
    }
    let title = m.title.trim().to_string();
    if title.is_empty() || title.chars().count() > MAX_QUICK_TITLE_CHARS {
        return Err(format!("title must have 1 to {MAX_QUICK_TITLE_CHARS} characters"));
    }
    let category = m.category.map(|c| c.trim().to_string()).filter(|c| !c.is_empty());
    if category
        .as_deref()
        .is_some_and(|c| c.chars().count() > MAX_LABEL_NAME_CHARS)
    {
        return Err(format!("category longer than {MAX_LABEL_NAME_CHARS} characters"));
    }
    if m.position.is_some_and(|p| !(0..=MAX_LABEL_POSITION).contains(&p)) {
        return Err(format!("position must be 0 to {MAX_LABEL_POSITION}"));
    }
    validate_body(&m.content, &m.attachment_ids)?;
    if m.children.len() > MAX_QUICK_CHILDREN {
        return Err(format!("more than {MAX_QUICK_CHILDREN} child messages"));
    }
    m.children
        .iter()
        .try_for_each(|c| validate_body(&c.content, &c.attachment_ids))?;
    let ids = m
        .attachment_ids
        .iter()
        .chain(m.children.iter().flat_map(|c| &c.attachment_ids));
    if ids.clone().collect::<HashSet<_>>().len() != ids.count() {
        return Err("an attachment is used twice".to_string());
    }
    Ok(QuickMessageInput {
        shortcut,
        title,
        background: clean_color(&m.background)?,
        color: clean_color(&m.color)?,
        category,
        ..m
    })
}

/// `Err` is a human-readable reason, returned as HTTP 400.
pub fn validate_reply(reply: &SendReplyRequest) -> Result<(), String> {
    let SendReplyRequest {
        client_message_id,
        content,
        attachment_ids,
        sticker_id,
        quote_message_id,
    } = reply;
    validate_client_id("clientMessageId", client_message_id)?;
    if quote_message_id.is_some() && (sticker_id.is_some() || !attachment_ids.is_empty()) {
        return Err("a quote goes with a text only".to_string());
    }
    if let Some(id) = sticker_id {
        // Form only: Zalo refuses an id it does not know.
        if id.len() != 20 || !id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err("stickerId must be 20 hexadecimal digits".to_string());
        }
        if !content.is_empty() || !attachment_ids.is_empty() {
            return Err("a sticker is sent alone, without content or attachments".to_string());
        }
        return Ok(());
    }
    validate_body(content, attachment_ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use contracts::Coordinates;

    #[test]
    fn labels_are_cleaned() {
        let label = |name: &str, shortcut: &str, background: &str| {
            clean_label(LabelInput {
                name: name.into(),
                shortcut: Some(shortcut.into()),
                background: background.into(),
                color: "#FFFFFF".into(),
                position: None,
                enabled: true,
                version: None,
            })
        };
        let ok = label("  KHÁCH PHÁ ", "q", "#F43F5E").unwrap();
        assert_eq!(
            (ok.name.as_str(), ok.shortcut.as_deref(), ok.background.as_str()),
            ("KHÁCH PHÁ", Some("Q"), "#f43f5e")
        );
        assert_eq!(label("a", " ", "#000000").unwrap().shortcut, None);
        assert_eq!(
            label("a", " ntva ", "#000000").unwrap().shortcut.as_deref(),
            Some("NTVA")
        );
        assert_eq!(label("a", "12", "#000000").unwrap().shortcut.as_deref(), Some("12"));
        for shortcut in ["0", "Đ", "-", "n t", "nguyen-anh", &"x".repeat(MAX_LABEL_CODE + 1)] {
            assert!(label("a", shortcut, "#000000").is_err(), "{shortcut}");
        }
        for background in ["", "red", "#fff", "#00000g", "000000", "#0000000"] {
            assert!(label("a", "1", background).is_err(), "{background}");
        }
        assert!(label(" ", "1", "#000000").is_err());
        assert!(label(&"x".repeat(MAX_LABEL_NAME_CHARS + 1), "1", "#000000").is_err());
    }

    #[test]
    fn quick_messages_are_cleaned() {
        let quick = |shortcut: &str, title: &str, content: &str| {
            clean_quick_message(QuickMessageInput {
                shortcut: Some(shortcut.into()),
                title: title.into(),
                background: "#FF0000".into(),
                color: "#ffffff".into(),
                category: Some(" ".into()),
                position: None,
                content: content.into(),
                attachment_ids: Vec::new(),
                children: Vec::new(),
                enabled: true,
                text_first: false,
                version: None,
            })
        };
        let ok = quick(" /Gia-12 ", " Giá ", "Dạ").unwrap();
        assert_eq!(
            (
                ok.shortcut.as_deref(),
                ok.title.as_str(),
                ok.background.as_str(),
                ok.category
            ),
            (Some("gia-12"), "Giá", "#ff0000", None)
        );
        assert_eq!(quick("/", "a", "b").unwrap().shortcut, None);
        for bad in ["/giá", "a b", &"x".repeat(21)] {
            assert!(quick(bad, "a", "b").is_err(), "{bad}");
        }
        assert!(quick("1", " ", "b").is_err());
        assert!(quick("1", "a", " ").is_err());
        let mut twice = quick("1", "a", "b").unwrap();
        twice.attachment_ids = vec!["x".into()];
        twice.children = vec![contracts::QuickChildInput {
            content: String::new(),
            attachment_ids: vec!["x".into()],
        }];
        assert!(clean_quick_message(twice).is_err());
    }

    #[test]
    fn notes_are_cleaned() {
        let note = |id: &str, content: &str, color: Option<&str>| {
            clean_note(NoteInput {
                client_note_id: id.into(),
                content: content.into(),
                color: color.map(Into::into),
                attachment_ids: Vec::new(),
            })
        };
        assert_eq!(
            note("abcdefgh", "x", Some("#FEF3C7")).unwrap().color.as_deref(),
            Some("#fef3c7")
        );
        assert_eq!(note("abcdefgh", "x", None).unwrap().color, None);
        assert!(note("abcdefgh", "x", Some("red")).is_err());
        assert!(note("short", "x", None).is_err());
        assert!(note("abcdefgh", " \n", None).is_err());
    }

    #[test]
    fn reply_validation() {
        let check = |id: &str, content: &str, attachments: &[&str], sticker: Option<&str>| {
            validate_reply(&SendReplyRequest {
                client_message_id: id.into(),
                content: content.into(),
                attachment_ids: attachments.iter().map(|a| a.to_string()).collect(),
                sticker_id: sticker.map(Into::into),
                quote_message_id: None,
            })
        };
        assert!(check("0b8f2c1e-6f1a-4c55-9d3e-1f2a3b4c5d6e", "Dạ shop còn hàng ạ", &[], None).is_ok());
        assert!(check("short", "x", &[], None).is_err());
        assert!(check("has space in it", "x", &[], None).is_err());
        assert!(check("abcdefgh", "   ", &[], None).is_err());
        assert!(check("abcdefgh", &"x".repeat(MAX_REPLY_CHARS + 1), &[], None).is_err());
        assert!(check("abcdefgh", "", &["a"], None).is_ok());
        assert!(check("abcdefgh", "", &["a", "a"], None).is_err());

        let sticker = Some("d90a1f6c2229cb779238");
        assert!(check("abcdefgh", "", &[], sticker).is_ok());
        assert!(check("abcdefgh", "hi", &[], sticker).is_err());
        assert!(check("abcdefgh", "", &["a"], sticker).is_err());
        for bad in [
            "",
            "d90a1f6c2229cb77923",
            "D90A1F6C2229CB779238",
            "../../../../../../etc",
        ] {
            assert!(check("abcdefgh", "", &[], Some(bad)).is_err(), "{bad}");
        }

        let quote = |content: &str, attachments: &[&str], sticker: Option<&str>| {
            validate_reply(&SendReplyRequest {
                client_message_id: "abcdefgh".into(),
                content: content.into(),
                attachment_ids: attachments.iter().map(|a| a.to_string()).collect(),
                sticker_id: sticker.map(Into::into),
                quote_message_id: Some(1),
            })
        };
        assert!(quote("Dạ còn ạ", &[], None).is_ok());
        assert!(quote("", &[], None).is_err());
        assert!(quote("Dạ còn ạ", &["a"], None).is_err());
        assert!(quote("", &[], sticker).is_err());
    }

    #[test]
    fn image_without_text_is_accepted_and_its_url_is_checked() {
        let with_url = |url: &str| MockWebhookRequest {
            content: String::new(),
            attachments: vec![InboundAttachment {
                kind: AttachmentKind::Image,
                url: Some(url.into()),
                ..Default::default()
            }],
            ..sample()
        };
        assert!(validate_inbound(&with_url("http://127.0.0.1:3002/images/a.png"), Utc::now()).is_ok());
        for bad in [
            "",
            "file:///etc/passwd",
            "ftp://x/a.png",
            "http://x/a b.png",
            "javascript:alert(1)",
        ] {
            assert!(validate_inbound(&with_url(bad), Utc::now()).is_err(), "{bad}");
        }
        let mut many = with_url("http://x/a.png");
        many.attachments = vec![many.attachments[0].clone(); MAX_ATTACHMENTS + 1];
        assert!(validate_inbound(&many, Utc::now()).is_err());
    }

    #[test]
    fn a_location_has_valid_coordinates_and_nothing_else() {
        let check = |kind, url: Option<&str>, at: Option<(f64, f64)>| {
            let coordinates = at.map(|(latitude, longitude)| Coordinates { latitude, longitude });
            let a = InboundAttachment {
                kind,
                url: url.map(Into::into),
                coordinates,
                ..Default::default()
            };
            validate_inbound(
                &MockWebhookRequest {
                    content: String::new(),
                    attachments: vec![a],
                    ..sample()
                },
                Utc::now(),
            )
        };
        let (location, image) = (AttachmentKind::Location, AttachmentKind::Image);
        assert!(check(location, None, Some((10.7642473, 106.65643139999999))).is_ok());
        assert!(check(location, None, Some((-90.0, 180.0))).is_ok());
        assert!(check(location, None, Some((106.6, 10.7))).is_err(), "swapped");
        assert!(check(location, None, Some((10.7, 180.1))).is_err());
        assert!(check(location, None, None).is_err());
        assert!(check(location, Some("http://x/a"), Some((10.7, 106.6))).is_err());
        assert!(check(image, Some("http://x/a.png"), Some((10.7, 106.6))).is_err());
        assert!(check(image, None, None).is_err());
    }

    #[test]
    fn a_link_needs_a_web_address_and_its_extras_never_lose_the_message() {
        let check = |a: InboundAttachment| {
            validate_inbound(
                &MockWebhookRequest {
                    content: String::new(),
                    attachments: vec![a],
                    ..sample()
                },
                Utc::now(),
            )
        };
        let link = |url: Option<&str>| InboundAttachment {
            kind: AttachmentKind::Link,
            url: url.map(Into::into),
            description: Some("x".repeat(5000)),
            thumbnail: Some("javascript:alert(1)".into()),
            ..Default::default()
        };
        assert!(check(link(Some("https://shopee.vn/iphone"))).is_ok());
        for bad in [None, Some(""), Some("javascript:alert(1)"), Some("zalo://x")] {
            assert!(check(link(bad)).is_err(), "{bad:?}");
        }
        assert!(
            check(InboundAttachment {
                kind: AttachmentKind::Image,
                ..link(Some("http://x/a.png"))
            })
            .is_err()
        );

        let (description, thumbnail) =
            clean_extras(Some(" iPhone\r\n 17 \u{202E}Pro "), Some("https://x/a.jpg".into()));
        assert_eq!(
            (description.as_deref(), thumbnail.as_deref()),
            (Some("iPhone 17 Pro"), Some("https://x/a.jpg"))
        );
        assert_eq!(
            clean_extras(Some(" \u{200B}\n"), Some("ftp://x/a.jpg".into())),
            (None, None)
        );
        assert_eq!(
            clean_extras(Some(&"đ".repeat(5000)), None).0.unwrap().chars().count(),
            MAX_DESCRIPTION_CHARS
        );
    }

    #[test]
    fn file_names_are_made_safe() {
        assert_eq!(clean_file_name("Báo giá iPhone 17.pdf"), "Báo giá iPhone 17.pdf");
        assert_eq!(clean_file_name("..\\..\\Windows/evil.exe"), "evil.exe");
        assert_eq!(clean_file_name("a\r\nSet-Cookie: \"x\".pdf"), "aSet-Cookie x.pdf");
        assert_eq!(clean_file_name("hoa\u{202E}fdp.exe"), "hoafdp.exe");
        for empty in ["", " ", "..", "a/", "\u{202E}"] {
            assert_eq!(clean_file_name(empty), "file", "{empty:?}");
        }
        let long = clean_file_name(&format!("{}.docx", "ă".repeat(400)));
        assert!(long.chars().count() == MAX_FILE_NAME_CHARS && long.ends_with(".docx"));
    }

    fn sample() -> MockWebhookRequest {
        MockWebhookRequest {
            platform: "mock".into(),
            channel_id: "oa-test-001".into(),
            message_id: "msg-1".into(),
            sender_id: "customer-1".into(),
            conversation_id: "conv-1".into(),
            content: "Shop ơi".into(),
            sent_at: Utc::now(),
            attachments: Vec::new(),
            quote_message_id: None,
        }
    }

    #[test]
    fn a_receipt_names_messages_and_is_not_from_the_future() {
        let check = |ids: Vec<String>, minutes: i64| {
            let receipt = MockReceiptRequest {
                platform: "mock".into(),
                channel_id: "oa".into(),
                conversation_id: "c".into(),
                event: contracts::ReceiptKind::Seen,
                message_ids: ids,
                at: Utc::now() + chrono::Duration::minutes(minutes),
            };
            validate_receipt(&receipt, Utc::now()).is_ok()
        };
        assert!(check(vec!["pm-1".into(), "pm-2".into()], 0));
        assert!(!check(vec![], 0));
        assert!(!check(vec!["pm-1".into(), "".into()], 0));
        assert!(!check(vec!["x".into(); MAX_RECEIPT_IDS + 1], 0));
        assert!(!check(vec!["pm-1".into()], 60));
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

        for (id, ok) in [("m-0", true), ("", false), ("a\nb", false)] {
            let quoting = MockWebhookRequest {
                quote_message_id: Some(id.into()),
                ..sample()
            };
            assert_eq!(validate_inbound(&quoting, Utc::now()).is_ok(), ok, "{id:?}");
        }
    }
}
