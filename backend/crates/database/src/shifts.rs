//! Ca làm việc of Chia theo ca: who is in a shift at a given time, and what makes a shift wrong. The shifts are
//! saved with their configuration ([`crate::assignment::save`]).

use chrono::{DateTime, Datelike, Days, NaiveDate, Utc};
use contracts::AssignmentShiftDto;

use crate::assignment::{minute_of_day, vietnam};

/// Shifts of one configuration.
pub const MAX_SHIFTS: usize = 100;
/// Staff in the list of a configuration of Chia theo ca, as on Vpage.
pub const MAX_STAFF: usize = 50;
/// Days off of one person in one configuration.
pub const MAX_DAYS_OFF: usize = 400;
const DAY: i32 = 1440;
const WEEK: i32 = 7 * DAY;

pub const WEEKDAYS: [&str; 7] = ["Thứ 2", "Thứ 3", "Thứ 4", "Thứ 5", "Thứ 6", "Thứ 7", "Chủ nhật"];

/// The minutes of the week the shift covers on `weekday`, `[start, end)`; `end` passes the end of the week for a
/// Sunday night shift.
fn span(weekday: i16, from: i16, to: i16) -> (i32, i32) {
    let (from, to) = (i32::from(from), i32::from(to));
    let start = (i32::from(weekday) - 1) * DAY + from;
    let length = if to > from { to - from } else { to + DAY - from };
    (start, start + length)
}

/// The shift is running now, by its days and hours, and did not start on one of `days_off`. A shift belongs to the
/// day it starts: a day off that day takes all of it, after midnight included.
pub fn running(now: DateTime<Utc>, shift: &AssignmentShiftDto, days_off: &[NaiveDate]) -> bool {
    let today = now.with_timezone(&vietnam()).date_naive();
    let m = today.weekday().num_days_from_monday() as i32 * DAY + minute_of_day(now);
    shift.weekdays.iter().any(|&weekday| {
        let (start, end) = span(weekday, shift.from, shift.to);
        // This week's, or last week's Sunday night shift still running on Monday.
        let at = if m >= start && m < end {
            m
        } else if m + WEEK >= start && m + WEEK < end {
            m + WEEK
        } else {
            return false;
        };
        let back = u64::try_from(at / DAY - start / DAY).unwrap_or(0);
        today
            .checked_sub_days(Days::new(back))
            .is_some_and(|started| !days_off.contains(&started))
    })
}

/// Someone is in one of these shifts now.
pub fn on_shift(now: DateTime<Utc>, shifts: &[AssignmentShiftDto], staff_id: i64, days_off: &[NaiveDate]) -> bool {
    shifts
        .iter()
        .any(|s| s.staff.contains(&staff_id) && running(now, s, days_off))
}

fn clock(m: i16) -> String {
    format!("{:02}:{:02}", m / 60, m % 60)
}

/// "Ca sáng (08:00 - 12:00)".
pub fn label(s: &AssignmentShiftDto) -> String {
    format!("{} ({} - {})", s.name.trim(), clock(s.from), clock(s.to))
}

/// What is wrong with the shifts of a configuration whose list is `listed`, in words for the person setting them.
pub fn check(shifts: &[AssignmentShiftDto], listed: &[i64]) -> Option<String> {
    if shifts.len() > MAX_SHIFTS {
        return Some(format!("Mỗi cấu hình có tối đa {MAX_SHIFTS} ca."));
    }
    for s in shifts {
        let name = s.name.trim();
        if name.is_empty() || name.chars().count() > 100 {
            return Some("Tên ca phải có từ 1 đến 100 ký tự.".into());
        }
        if s.weekdays.is_empty() {
            return Some(format!("Ca \"{name}\" chưa chọn ngày làm việc nào."));
        }
        let mut days = s.weekdays.clone();
        days.sort_unstable();
        days.dedup();
        if days.len() != s.weekdays.len() || days.iter().any(|d| !(1..=7).contains(d)) {
            return Some(format!("Ngày làm việc của ca \"{name}\" không đúng."));
        }
        if !(0..1440).contains(&s.from) || !(0..1440).contains(&s.to) {
            return Some(format!("Giờ của ca \"{name}\" không đúng."));
        }
        if s.from == s.to {
            return Some(format!("Ca {} có giờ bắt đầu trùng giờ kết thúc.", label(s)));
        }
        if let Some(id) = s.staff.iter().find(|id| !listed.contains(id)) {
            return Some(format!(
                "Ca \"{name}\" có nhân viên (mã {id}) không nằm trong danh sách nhân viên của cấu hình."
            ));
        }
        let mut staff = s.staff.clone();
        staff.sort_unstable();
        staff.dedup();
        if staff.len() != s.staff.len() {
            return Some(format!("Ca \"{name}\" có một nhân viên hai lần."));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn shift(weekdays: &[i16], from: &str, to: &str) -> AssignmentShiftDto {
        let m = |t: &str| {
            let (h, mi) = t.split_once(':').unwrap();
            h.parse::<i16>().unwrap() * 60 + mi.parse::<i16>().unwrap()
        };
        AssignmentShiftDto {
            id: None,
            name: "Ca".into(),
            weekdays: weekdays.to_vec(),
            from: m(from),
            to: m(to),
            staff: vec![1],
        }
    }

    /// A Vietnam time, as UTC. 2026-12-14 is a Monday.
    fn vn(day: u32, h: u32, mi: u32) -> DateTime<Utc> {
        vietnam()
            .with_ymd_and_hms(2026, 12, day, h, mi, 0)
            .unwrap()
            .with_timezone(&Utc)
    }

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
    }

    #[test]
    fn a_day_shift_covers_its_hours_on_its_days_only() {
        let s = shift(&[1, 3], "08:00", "12:00");
        assert!(!running(vn(14, 7, 59), &s, &[]));
        assert!(running(vn(14, 8, 0), &s, &[]));
        assert!(running(vn(14, 11, 59), &s, &[]));
        assert!(!running(vn(14, 12, 0), &s, &[]), "the end is not in it");
        assert!(!running(vn(15, 9, 0), &s, &[]), "Tuesday");
        assert!(running(vn(16, 9, 0), &s, &[]), "Wednesday");
        assert!(running(vn(21, 9, 0), &s, &[]), "next Monday");
    }

    #[test]
    fn a_night_shift_runs_past_midnight_and_a_day_off_takes_all_of_it() {
        let s = shift(&[1], "22:00", "06:00");
        assert!(running(vn(14, 23, 0), &s, &[]));
        assert!(running(vn(15, 5, 59), &s, &[]), "Tuesday morning is Monday's shift");
        assert!(!running(vn(15, 6, 0), &s, &[]));
        assert!(!running(vn(15, 23, 0), &s, &[]), "not on Tuesday");
        assert!(!running(vn(15, 2, 0), &s, &[date(14)]), "off on Monday");
        assert!(running(vn(15, 2, 0), &s, &[date(15)]), "off on Tuesday changes nothing");
    }

    #[test]
    fn a_sunday_night_shift_ends_on_monday_morning() {
        let s = shift(&[7], "20:00", "02:00");
        assert!(running(vn(20, 21, 0), &s, &[]));
        assert!(running(vn(21, 1, 0), &s, &[]), "Monday 01:00");
        assert!(!running(vn(21, 1, 0), &s, &[date(20)]), "Sunday off");
        assert!(!running(vn(21, 2, 0), &s, &[]));
    }

    #[test]
    fn only_the_staff_of_a_running_shift_are_on_shift() {
        let mut morning = shift(&[1, 2, 3, 4, 5], "08:00", "12:00");
        morning.staff = vec![1, 2];
        let mut evening = shift(&[1, 2, 3, 4, 5], "13:30", "17:30");
        evening.staff = vec![2, 3];
        let both = [morning, evening];
        assert!(on_shift(vn(16, 9, 0), &both, 1, &[]));
        assert!(!on_shift(vn(16, 9, 0), &both, 3, &[]));
        assert!(!on_shift(vn(16, 12, 30), &both, 2, &[]), "lunch");
        assert!(on_shift(vn(16, 17, 0), &both, 3, &[]));
        assert!(!on_shift(vn(16, 17, 0), &both, 3, &[date(16)]), "day off");
        assert!(!on_shift(vn(19, 9, 0), &both, 1, &[]), "Saturday");
    }

    #[test]
    fn wrong_shifts_are_refused() {
        assert_eq!(check(&[shift(&[1, 2], "08:00", "12:00")], &[1]), None);
        assert!(check(&[shift(&[], "08:00", "12:00")], &[1]).is_some(), "no day");
        assert!(
            check(&[shift(&[1, 1], "08:00", "12:00")], &[1]).is_some(),
            "a day twice"
        );
        assert!(check(&[shift(&[8], "08:00", "12:00")], &[1]).is_some(), "no such day");
        assert_eq!(
            check(&[shift(&[1], "08:00", "08:00")], &[1]).unwrap(),
            "Ca Ca (08:00 - 08:00) có giờ bắt đầu trùng giờ kết thúc."
        );
        assert!(
            check(&[shift(&[1], "08:00", "12:00")], &[2])
                .unwrap()
                .contains("không nằm trong danh sách")
        );
        let mut blank = shift(&[1], "08:00", "12:00");
        blank.name = "  ".into();
        assert!(check(&[blank], &[1]).is_some());
    }
}
