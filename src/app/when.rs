//! When a clip was saved, in words: "Today, 14:22". The words are English like the rest of
//! the app; the clock and the month names follow Windows' region settings.

use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Globalization::{
    ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx, GetTimeFormatEx, TIME_NOSECONDS,
};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::core::PCWSTR;

/// Windows counts 100 ns steps from 1601; this is 1970 in them.
const UNIX_START: u64 = 116_444_736_000_000_000;

/// `time` as seen at `now`; empty when Windows cannot tell.
pub fn saved(time: SystemTime, now: SystemTime) -> String {
    words(time, now).unwrap_or_default()
}

fn words(time: SystemTime, now: SystemTime) -> Option<String> {
    let (then, today) = (local(time)?, local(now)?);
    let day = match day(&then, &today) {
        Day::Today => "Today".to_string(),
        Day::Yesterday => "Yesterday".to_string(),
        Day::ThisYear => date(&then, "d MMM")?,
        Day::Earlier => date(&then, "d MMM yyyy")?,
    };
    Some(format!("{day}, {}", clock(&then)?))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Day {
    Today,
    Yesterday,
    ThisYear,
    Earlier,
}

fn day(then: &SYSTEMTIME, today: &SYSTEMTIME) -> Day {
    match day_number(today) - day_number(then) {
        0 => Day::Today,
        1 => Day::Yesterday,
        _ if then.wYear == today.wYear => Day::ThisYear,
        _ => Day::Earlier,
    }
}

/// Days counted through the calendar, so two dates can be compared. Years start in March
/// here, which puts the leap day at their end.
fn day_number(date: &SYSTEMTIME) -> i64 {
    let (year, month) = (i64::from(date.wYear), i64::from(date.wMonth));
    let (year, month) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let before_month = (153 * month + 2) / 5;
    year * 365 + year / 4 - year / 100 + year / 400 + before_month + i64::from(date.wDay)
}

fn local(time: SystemTime) -> Option<SYSTEMTIME> {
    let since = time.duration_since(UNIX_EPOCH).ok()?;
    let ticks = u64::try_from(since.as_nanos() / 100).ok()? + UNIX_START;
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: every pointer is to a live local of the right type.
    unsafe {
        FileTimeToSystemTime(&file, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some(local)
}

fn clock(time: &SYSTEMTIME) -> Option<String> {
    let mut buffer = [0u16; 80];
    // SAFETY: `time` outlives the call, and the buffer's length goes with it.
    let length = unsafe {
        GetTimeFormatEx(
            PCWSTR::null(),
            TIME_NOSECONDS,
            Some(time),
            PCWSTR::null(),
            Some(&mut buffer),
        )
    };
    written(&buffer, length)
}

fn date(time: &SYSTEMTIME, format: &str) -> Option<String> {
    let mut buffer = [0u16; 80];
    let format = windows::core::HSTRING::from(format);
    // SAFETY: `time` and `format` outlive the call, and the buffer's length goes with it.
    let length = unsafe {
        GetDateFormatEx(
            PCWSTR::null(),
            ENUM_DATE_FORMATS_FLAGS(0),
            Some(time),
            &format,
            Some(&mut buffer),
            PCWSTR::null(),
        )
    };
    written(&buffer, length)
}

/// What Windows wrote: `length` counts the zero at the end, and 0 means it failed.
fn written(buffer: &[u16], length: i32) -> Option<String> {
    let letters = usize::try_from(length).ok()?.checked_sub(1)?;
    Some(String::from_utf16_lossy(buffer.get(..letters)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(year: u16, month: u16, day: u16) -> SYSTEMTIME {
        SYSTEMTIME {
            wYear: year,
            wMonth: month,
            wDay: day,
            ..Default::default()
        }
    }

    #[test]
    fn recent_days_are_named() {
        let today = on(2026, 12, 18);
        assert_eq!(day(&on(2026, 12, 18), &today), Day::Today);
        assert_eq!(day(&on(2026, 12, 17), &today), Day::Yesterday);
        assert_eq!(day(&on(2026, 12, 16), &today), Day::ThisYear);
        assert_eq!(day(&on(2025, 12, 18), &today), Day::Earlier);
    }

    #[test]
    fn yesterday_works_across_months_years_and_leap_days() {
        assert_eq!(day(&on(2026, 12, 31), &on(2027, 1, 1)), Day::Yesterday);
        assert_eq!(day(&on(2028, 2, 29), &on(2028, 3, 1)), Day::Yesterday);
        assert_eq!(day(&on(2026, 2, 28), &on(2026, 3, 1)), Day::Yesterday);
        assert_eq!(day(&on(2028, 2, 28), &on(2028, 3, 1)), Day::ThisYear);
    }

    #[test]
    fn a_clip_dated_in_the_future_shows_its_date() {
        assert_eq!(day(&on(2026, 12, 19), &on(2026, 12, 18)), Day::ThisYear);
    }

    #[test]
    fn a_clip_saved_just_now_says_today_and_the_time() {
        let now = SystemTime::now();
        let text = saved(now, now);
        let (day, clock) = text.split_once(", ").expect("a day and a time");
        assert_eq!(day, "Today");
        assert!(clock.chars().any(|c| c.is_numeric()), "{clock}");
    }
}
