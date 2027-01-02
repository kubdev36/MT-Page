//! Phone numbers and email addresses found in what a customer writes (Vpage: "Vpage tự nhận số điện thoại, email
//! từ tin nhắn"), and the customer details a staff member types in.
//!
//! A phone is a Vietnamese mobile (10 digits, 03 05 07 08 09) or landline (11 digits, 02), written with spaces, dots
//! or dashes between groups, and +84 or 84 in place of the first 0. It is kept as `0` and the digits. Digits are read
//! in groups split by those separators: groups next to each other are joined until they make one number, so that
//! two numbers in a row are both found, while an IMEI (15 digits), a price (12.990.000) or an order code is not.

use contracts::CustomerInput;

/// Longest name a staff member may type; Zalo's display names are shorter.
pub const MAX_CUSTOMER_NAME_CHARS: usize = 100;
pub const MAX_CUSTOMER_ADDRESS_CHARS: usize = 300;
const MAX_EMAIL_CHARS: usize = 254;

/// The phones in `text`, as `0xxxxxxxxx`, each once, in the order they are written.
pub fn find_phones(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for run in digit_runs(text) {
        let mut i = 0;
        while i < run.len() {
            let mut digits = String::new();
            let mut matched = None;
            for (j, group) in run.iter().enumerate().skip(i) {
                digits.push_str(group);
                if digits.len() > 12 {
                    break;
                }
                if let Some(phone) = normalize_phone(&digits) {
                    matched = Some((j, phone));
                    break;
                }
            }
            match matched {
                Some((j, phone)) => {
                    if !found.contains(&phone) {
                        found.push(phone);
                    }
                    i = j + 1;
                }
                None => i += 1,
            }
        }
    }
    found
}

/// The email addresses in `text`, lower case, each once, in the order they are written.
pub fn find_emails(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    for (at, &c) in chars.iter().enumerate() {
        if c != '@' {
            continue;
        }
        let mut start = at;
        while start > 0 && is_local_char(chars[start - 1]) {
            start -= 1;
        }
        let mut end = at + 1;
        while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '.' || chars[end] == '-') {
            end += 1;
        }
        let local: String = chars[start..at].iter().collect();
        let domain: String = chars[at + 1..end].iter().collect();
        let local = local.trim_start_matches('.');
        let domain = domain.trim_end_matches(['.', '-']);
        let email = format!("{local}@{domain}").to_lowercase();
        if valid_email(&email) && !found.contains(&email) {
            found.push(email);
        }
    }
    found
}

/// What a staff member typed, cleaned: trimmed, empty = cleared, the phone as `0xxxxxxxxx`. A field not sent stays
/// not sent (outer `None`).
pub fn clean_customer(input: CustomerInput) -> Result<CustomerInput, String> {
    let given = |f: &Option<Option<String>>| f.is_some();
    let (name_given, phone_given, email_given, address_given) = (
        given(&input.name),
        given(&input.phone),
        given(&input.email),
        given(&input.address),
    );
    let some = |s: Option<Option<String>>| s.flatten().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let keep = |given: bool, v: Option<String>| given.then_some(v);
    let name = some(input.name);
    if name
        .as_ref()
        .is_some_and(|n| n.chars().count() > MAX_CUSTOMER_NAME_CHARS)
    {
        return Err(format!("Tên dài quá {MAX_CUSTOMER_NAME_CHARS} ký tự."));
    }
    let phone = match some(input.phone) {
        None => None,
        Some(p) => match find_phones(&p).as_slice() {
            [one] if only_phone(&p) => Some(one.clone()),
            _ => return Err("Số điện thoại không đúng: cần 10 số (di động) hoặc 11 số (máy bàn 02).".into()),
        },
    };
    let email = match some(input.email) {
        None => None,
        Some(e) => {
            let e = e.to_lowercase();
            if !valid_email(&e) {
                return Err("Email không đúng.".into());
            }
            Some(e)
        }
    };
    let address = some(input.address);
    if address
        .as_ref()
        .is_some_and(|a| a.chars().count() > MAX_CUSTOMER_ADDRESS_CHARS)
    {
        return Err(format!("Địa chỉ dài quá {MAX_CUSTOMER_ADDRESS_CHARS} ký tự."));
    }
    Ok(CustomerInput {
        name: keep(name_given, name),
        phone: keep(phone_given, phone),
        email: keep(email_given, email),
        address: keep(address_given, address),
    })
}

/// Groups of digits split by one separator each; a run ends at anything else. A `+` may start a run.
fn digit_runs(text: &str) -> Vec<Vec<String>> {
    let chars: Vec<char> = text.chars().collect();
    let mut runs = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let plus = chars[i] == '+' && chars.get(i + 1).is_some_and(char::is_ascii_digit);
        if !(chars[i].is_ascii_digit() || plus) {
            i += 1;
            continue;
        }
        if plus {
            i += 1;
        }
        let mut groups = vec![String::new()];
        while i < chars.len() {
            let c = chars[i];
            if c.is_ascii_digit() {
                groups.last_mut().unwrap().push(c);
                i += 1;
            } else if matches!(c, ' ' | '.' | '-') && chars.get(i + 1).is_some_and(char::is_ascii_digit) {
                groups.push(String::new());
                i += 1;
            } else {
                break;
            }
        }
        runs.push(groups);
    }
    runs
}

/// `digits` as a phone, `0` first, or `None`.
fn normalize_phone(digits: &str) -> Option<String> {
    let local = match digits.strip_prefix("84") {
        // 84 then the number without its 0: 9 digits (mobile) or 10 (landline).
        Some(rest) if matches!(rest.len(), 9 | 10) && !rest.starts_with('0') => format!("0{rest}"),
        _ => digits.to_string(),
    };
    let b = local.as_bytes();
    let mobile = b.len() == 10 && b[0] == b'0' && matches!(b[1], b'3' | b'5' | b'7' | b'8' | b'9');
    let landline = b.len() == 11 && b[0] == b'0' && b[1] == b'2';
    (mobile || landline).then_some(local)
}

/// Nothing but a phone and the signs it is written with.
fn only_phone(s: &str) -> bool {
    s.chars()
        .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '.' | '-' | '+' | '(' | ')'))
}

fn is_local_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-')
}

fn valid_email(email: &str) -> bool {
    let Some((local, domain)) = email.split_once('@') else {
        return false;
    };
    let tld = domain.rsplit('.').next().unwrap_or("");
    email.len() <= MAX_EMAIL_CHARS
        && !local.is_empty()
        && local.chars().all(is_local_char)
        && domain.contains('.')
        && !domain.starts_with(['.', '-'])
        && !domain.contains("..")
        && domain
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        && tld.len() >= 2
        && tld.chars().all(|c| c.is_ascii_alphabetic())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phones(text: &str) -> Vec<String> {
        find_phones(text)
    }

    #[test]
    fn the_ways_customers_write_a_mobile_number() {
        for text in [
            "0909123456",
            "sdt 0909123456 nha shop",
            "SĐT:0909123456",
            "0909 123 456",
            "0909.123.456",
            "0909-123-456",
            "090 912 3456",
            "+84909123456",
            "+84 909 123 456",
            "84909123456",
            "số em là 0909123456.",
        ] {
            assert_eq!(phones(text), ["0909123456"], "{text}");
        }
    }

    #[test]
    fn every_mobile_prefix_and_a_landline() {
        for p in ["0312345678", "0512345678", "0712345678", "0812345678", "0912345678"] {
            assert_eq!(phones(p), [p]);
        }
        assert_eq!(phones("bàn 028 3822 1234"), ["02838221234"]);
        assert_eq!(phones("+84 28 3822 1234"), ["02838221234"]);
    }

    #[test]
    fn not_a_phone() {
        for text in [
            "IMEI 356938035643809",      // 15 digits
            "giá 12.990.000đ",           // a price
            "0123456789",                // 01 is not a mobile prefix any more
            "0612345678",                // nor 06
            "090912345",                 // 9 digits
            "09091234567",               // 11 digits, not 02
            "mã đơn 202612210001",       // an order code
            "ngày 21/12/2026 lúc 10:30", // a date
            "iPhone 15 Pro Max 256GB",
        ] {
            assert!(phones(text).is_empty(), "{text}: {:?}", phones(text));
        }
    }

    #[test]
    fn two_numbers_are_both_found_in_order_and_once() {
        assert_eq!(phones("0909123456 hoặc 0912345678"), ["0909123456", "0912345678"]);
        // Written right after each other, only a space between.
        assert_eq!(phones("0909123456 0912345678"), ["0909123456", "0912345678"]);
        assert_eq!(phones("0909123456, gọi 0909 123 456 cũng được"), ["0909123456"]);
    }

    #[test]
    fn a_number_next_to_other_digits_is_still_found() {
        assert_eq!(phones("đơn 123 0909123456"), ["0909123456"]);
        assert_eq!(phones("0909123456 lấy 2 cái"), ["0909123456"]);
    }

    #[test]
    fn emails() {
        assert_eq!(
            find_emails("mail em: Lan.Nguyen@Gmail.com nha"),
            ["lan.nguyen@gmail.com"]
        );
        assert_eq!(find_emails("a@b.vn, c_d+1@x.com.vn."), ["a@b.vn", "c_d+1@x.com.vn"]);
        assert!(find_emails("@shop ơi").is_empty());
        assert!(find_emails("giá 10@ đồng").is_empty());
        assert!(find_emails("a@localhost").is_empty());
        assert!(find_emails("x@y.c0m").is_empty());
    }

    #[test]
    fn what_a_staff_member_types_is_cleaned() {
        let input = |name: &str, phone: &str, email: &str, address: &str| CustomerInput {
            name: Some(Some(name.into())),
            phone: Some(Some(phone.into())),
            email: Some(Some(email.into())),
            address: Some(Some(address.into())),
        };
        let c = clean_customer(input("  Chị Lan ", "+84 909.123.456", " LAN@Gmail.com ", " 12 Lê Lợi ")).unwrap();
        assert_eq!(c.name, Some(Some("Chị Lan".into())));
        assert_eq!(c.phone, Some(Some("0909123456".into())));
        assert_eq!(c.email, Some(Some("lan@gmail.com".into())));
        assert_eq!(c.address, Some(Some("12 Lê Lợi".into())));

        // Empty = cleared, which is not the same as not sent.
        let empty = clean_customer(input(" ", "", "  ", "")).unwrap();
        let cleared = CustomerInput {
            name: Some(None),
            phone: Some(None),
            email: Some(None),
            address: Some(None),
        };
        assert_eq!(empty, cleared);
        assert_eq!(
            clean_customer(CustomerInput::default()).unwrap(),
            CustomerInput::default()
        );
        let only_address = CustomerInput {
            address: Some(Some(" 1 Hai Bà Trưng ".into())),
            ..Default::default()
        };
        let c = clean_customer(only_address).unwrap();
        assert_eq!((c.name, c.phone, c.email), (None, None, None));
        assert_eq!(c.address, Some(Some("1 Hai Bà Trưng".into())));

        assert!(clean_customer(input("", "0909123", "", "")).is_err());
        assert!(clean_customer(input("", "0909123456 0912345678", "", "")).is_err());
        assert!(clean_customer(input("", "gọi 0909123456", "", "")).is_err());
        assert!(clean_customer(input("", "", "lan@", "")).is_err());
        assert!(clean_customer(input(&"a".repeat(101), "", "", "")).is_err());
    }
}
