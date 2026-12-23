//! Days as people name them, by the clock of this place.

const DAY: i64 = 86400;
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const WEEKDAYS: [&str; 7] = ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"];

/// Seconds this place is ahead of UTC now.
#[cfg(unix)]
pub fn offset() -> i64 {
    let now = crate::unix_now() as libc::time_t;
    let mut at = std::mem::MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: both point to values of our own; zeroes are a valid `tm` when it fails
    unsafe {
        libc::localtime_r(&now, at.as_mut_ptr());
        at.assume_init().tm_gmtoff
    }
}

#[cfg(windows)]
pub fn offset() -> i64 {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let mut zone: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: it only writes to `zone`. 2 is summer time
    let extra = match unsafe { GetTimeZoneInformation(&mut zone) } {
        2 => zone.DaylightBias,
        _ => zone.StandardBias,
    };
    -60 * (zone.Bias + extra) as i64
}

/// Days since 1970 of a date.
fn days(y: i64, m: i64, d: i64) -> i64 {
    // counting years from March so the leap day comes last
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    y * 365 + y / 4 - y / 100 + y / 400 + (m * 153 + 2) / 5 + d - 1 - 719_468
}

/// The date so many days since 1970.
fn date(days: i64) -> (i64, usize, i64) {
    let mut y = 1970 + days / 366;
    while self::days(y + 1, 1, 1) <= days {
        y += 1;
    }
    let m = (1..=12).rev().find(|m| self::days(y, *m, 1) <= days).unwrap_or(1);
    (y, m as usize, days - self::days(y, m, 1) + 1)
}

/// "2026-12-15T14:00:01+00:00" in seconds since 1970. YouTube's times are always in UTC.
pub fn unix_time(s: &str) -> Option<u64> {
    let mut n = s.split(|c: char| !c.is_ascii_digit()).map(|p| p.parse::<i64>().ok());
    let mut part = || n.next().flatten();
    let (y, m, d, h, min, sec) = (part()?, part()?, part()?, part()?, part()?, part()?);
    u64::try_from(days(y, m, d) * DAY + h * 3600 + min * 60 + sec).ok()
}

/// "Dec 23, 2026, 1:27:11 PM CET" or "23.12.2026, 13:27:11 MEZ" in seconds since 1970, by a clock `offset` ahead of UTC.
pub fn written(s: &str, offset: i64) -> Option<u64> {
    let parts: Vec<&str> = s.split(|c: char| !c.is_alphanumeric()).filter(|p| !p.is_empty()).collect();
    let year = parts.iter().position(|p| p.len() == 4 && p.parse::<i64>().is_ok())?;
    let before: Vec<i64> = parts[..year].iter().filter_map(|p| p.parse().ok()).collect();
    let named = parts[..year].iter().find_map(|p| MONTHS.iter().position(|m| p.get(..3).is_some_and(|p| p.eq_ignore_ascii_case(m))));
    let (d, m) = match (before.as_slice(), named) {
        ([d], Some(m)) => (*d, m as i64 + 1),
        ([d, m], None) => (*d, *m),
        _ => return None,
    };
    let clock: Vec<i64> = parts[year + 1..].iter().map_while(|p| p.parse().ok()).collect();
    let &[h, min, sec] = clock.as_slice() else { return None };
    let h = match parts.get(year + 4).map(|p| p.to_uppercase()).as_deref() {
        Some("PM") => h % 12 + 12,
        Some("AM") => h % 12,
        _ => h,
    };
    (1..=31).contains(&d).then_some(())?;
    (1..=12).contains(&m).then_some(())?;
    u64::try_from(days(parts[year].parse().ok()?, m, d) * DAY + h * 3600 + min * 60 + sec - offset).ok()
}

/// The day of a time, seen from `now`: "Today", "Monday", "Dec 3", or with its year when that's another.
pub fn day(at: u64, now: u64, offset: i64) -> String {
    let of = |t: u64| (t as i64 + offset).div_euclid(DAY);
    let (then, today) = (of(at), of(now));
    let (y, m, d) = date(then);
    match today - then {
        ..=0 => "Today".into(),
        1 => "Yesterday".into(),
        2..=6 => WEEKDAYS[then.rem_euclid(7) as usize].into(),
        _ if y == date(today).0 => format!("{} {d}", MONTHS[m - 1]),
        _ => format!("{} {d}, {y}", MONTHS[m - 1]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_read() {
        assert_eq!(unix_time("1970-01-01T00:00:00+00:00"), Some(0));
        assert_eq!(unix_time("2024-02-29T12:00:00+00:00"), Some(1_709_208_000));
        assert_eq!(unix_time("yesterday"), None);
        let noon = unix_time("2026-12-23T12:27:11Z");
        for s in ["Dec 23, 2026, 1:27:11\u{202f}PM CET", "23 Dec 2026, 13:27:11 CET", "23.12.2026, 13:27:11 MEZ"] {
            assert_eq!(written(s, 3600), noon, "{s}");
        }
        assert_eq!(written("Jan 2, 2025, 12:05:00 AM UTC", 0), unix_time("2025-01-02T00:05:00Z"));
        assert!(["", "Jan 1", "Watched 2024", "99.99.2024, 1:2:3"].iter().all(|s| written(s, 0).is_none()));
    }

    #[test]
    fn days_are_named_from_today() {
        let at = |s: &str| unix_time(&format!("{s}T23:30:00Z")).unwrap();
        let now = at("2026-12-23");
        let named = |s, offset| day(at(s), now, offset);
        let days: Vec<_> = ["2026-12-23", "2026-12-22", "2026-12-21", "2026-12-16", "2025-12-31", "2024-02-29"].map(|s| named(s, 0)).into();
        assert_eq!(days, ["Today", "Yesterday", "Monday", "Dec 16", "Dec 31, 2025", "Feb 29, 2024"]);
        // half past eleven there is already the next day here
        assert_eq!(day(at("2026-12-22"), now - 86400 / 2, 3600), "Today");
        assert!((-13 * 3600..=14 * 3600).contains(&offset()));
    }
}
