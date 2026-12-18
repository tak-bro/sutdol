//! Ports self-improve.py `utc_now`, `utc_stamp`, `utc_today`: IMPROVE_NOW (ISO) pins the clock.

use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since the Unix epoch, UTC.
pub fn utc_now() -> i64 {
    match std::env::var("IMPROVE_NOW") {
        Ok(v) if !v.is_empty() => parse_iso(&v, local_offset_secs).unwrap_or_else(|| {
            eprintln!("sutdol: bad IMPROVE_NOW: {v}");
            std::process::exit(2)
        }),
        _ => SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64),
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ`.
pub fn utc_stamp() -> String {
    stamp(utc_now())
}

/// `YYYY-MM-DD` (UTC).
pub fn utc_today() -> String {
    stamp(utc_now())[..10].to_string()
}

pub fn stamp(epoch: i64) -> String {
    let (days, rem) = (epoch.div_euclid(86400), epoch.rem_euclid(86400));
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Days since the epoch of a `YYYY-MM-DD` date (Python `date.fromisoformat`); None when it is not a real date.
pub fn day_number(date: &str) -> Option<i64> {
    let b = date.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || !digits(0..4)
        || !digits(5..7)
        || !digits(8..10)
    {
        return None;
    }
    let (y, m, d) = (
        date[..4].parse().ok()?,
        date[5..7].parse().ok()?,
        date[8..].parse().ok()?,
    );
    let n = days_from_civil(y, m, d);
    (y >= 1 && civil_from_days(n) == (y, m, d)).then_some(n)
}

/// `YYYY-MM-DD` of a day number (`date.isoformat()`).
pub fn day_string(days: i64) -> String {
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Python `datetime.fromisoformat(v.replace("Z", "+00:00")).astimezone(utc)`; a naive value is local time.
/// Accepts `YYYY-MM-DD[T| ]HH:MM[:SS[.ffffff]][+HH:MM|-HH:MM|Z]` and a bare date.
fn parse_iso(v: &str, local_offset: impl Fn() -> i64) -> Option<i64> {
    let v = v.replace('Z', "+00:00");
    let (date, rest) = match v.find(['T', ' ']) {
        Some(i) => (&v[..i], &v[i + 1..]),
        None => (v.as_str(), ""),
    };
    let mut dp = date.split('-');
    let (y, m, d) = (
        dp.next()?.parse::<i64>().ok()?,
        dp.next()?.parse::<i64>().ok()?,
        dp.next()?.parse::<i64>().ok()?,
    );
    if dp.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let (time, offset) = match rest.rfind(['+', '-']) {
        Some(i) => {
            let sign = if rest.as_bytes()[i] == b'-' { -1 } else { 1 };
            let mut op = rest[i + 1..].split(':');
            let (oh, om) = (
                op.next()?.parse::<i64>().ok()?,
                op.next().map_or(Some(0), |x| x.parse::<i64>().ok())?,
            );
            (&rest[..i], Some(sign * (oh * 3600 + om * 60)))
        }
        None => (rest, None),
    };
    let mut secs = 0;
    if !time.is_empty() {
        let main = time.split('.').next()?;
        let parts: Vec<i64> = main
            .split(':')
            .map(|x| x.parse().ok())
            .collect::<Option<_>>()?;
        if !(2..=3).contains(&parts.len()) {
            return None;
        }
        secs = parts[0] * 3600 + parts[1] * 60 + parts.get(2).copied().unwrap_or(0);
    }
    let local = days_from_civil(y, m, d) * 86400 + secs;
    Some(local - offset.unwrap_or_else(local_offset))
}

/// Local UTC offset in seconds (current, from `date +%z`); only a naive IMPROVE_NOW needs it.
fn local_offset_secs() -> i64 {
    let out = Command::new("date").arg("+%z").output().ok();
    let z = out
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    if z.len() != 5 {
        return 0;
    }
    let sign = if z.starts_with('-') { -1 } else { 1 };
    let (h, m) = (
        z[1..3].parse::<i64>().unwrap_or(0),
        z[3..5].parse::<i64>().unwrap_or(0),
    );
    sign * (h * 3600 + m * 60)
}

// Howard Hinnant's civil-date algorithms.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    // python3: datetime.fromisoformat("2026-11-08T01:00:00+00:00").timestamp() == 1794099600
    #[test]
    fn pinned_now_round_trips_through_stamp() {
        let t = parse_iso("2026-11-08T01:00:00Z", || 0).unwrap();
        assert_eq!(t, 1_794_099_600);
        assert_eq!(stamp(t), "2026-11-08T01:00:00Z");
        assert_eq!(&stamp(t)[..10], "2026-11-08");
    }

    #[test]
    fn offsets_and_fractions_convert_to_utc() {
        // 2026-11-08T10:30:15.123456+09:00 -> 01:30:15Z (microseconds dropped by utc_stamp)
        let t = parse_iso("2026-11-08T10:30:15.123456+09:00", || 0).unwrap();
        assert_eq!(stamp(t), "2026-11-08T01:30:15Z");
        assert_eq!(
            stamp(parse_iso("2026-11-08 01:00", || 3600).unwrap()),
            "2026-11-08T00:00:00Z"
        );
        assert_eq!(parse_iso("garbage", || 0), None);
    }

    #[test]
    fn day_numbers_round_trip_and_reject_bad_dates() {
        // python3: date(2026,11,8).toordinal() - date(1970,1,1).toordinal() == 20765
        assert_eq!(day_number("2026-11-08"), Some(20765));
        assert_eq!(day_string(20765 - 3), "2026-11-05");
        assert_eq!(day_number("2026-02-30"), None);
        assert_eq!(day_number("2026-2-3"), None);
        assert_eq!(day_number("20261108"), None);
    }
}
