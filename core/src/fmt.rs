//! Formatting without `alloc` and without `std`.
//!
//! The display font is ASCII-only, so the Spanish strings here avoid accents.
//! The API uses the same helpers, which keeps what the screen says and what the
//! JSON says in agreement.

use core::fmt::{self, Write};

/// Round a float to `decimals` and write it with exactly that many decimals.
pub fn fmt_fixed(w: &mut impl Write, value: f32, decimals: u8) -> fmt::Result {
    let scale = 10i64.pow(decimals as u32);
    let scaled = if value >= 0.0 {
        (value * scale as f32 + 0.5) as i64
    } else {
        (value * scale as f32 - 0.5) as i64
    };
    let negative = scaled < 0;
    let absolute = scaled.unsigned_abs();
    if negative {
        w.write_str("-")?;
    }
    write!(w, "{}", absolute / scale as u64)?;
    if decimals > 0 {
        write!(
            w,
            ".{:0width$}",
            absolute % scale as u64,
            width = decimals as usize
        )?;
    }
    Ok(())
}

/// Temperature with one decimal.
pub fn fmt_temp(w: &mut impl Write, temp_c: f32) -> fmt::Result {
    fmt_fixed(w, temp_c, 1)
}

/// Pressure with one decimal.
pub fn fmt_pressure(w: &mut impl Write, hpa: f32) -> fmt::Result {
    fmt_fixed(w, hpa, 1)
}

/// Percentage without decimals.
pub fn fmt_percent(w: &mut impl Write, percent: f32) -> fmt::Result {
    fmt_fixed(w, percent, 0)
}

/// Days remaining, shown with one decimal below ten days.
pub fn fmt_days(w: &mut impl Write, days: f32) -> fmt::Result {
    if days >= 10.0 {
        fmt_fixed(w, days, 0)
    } else {
        fmt_fixed(w, days, 1)
    }
}

/// Howard Hinnant's `civil_from_days` algorithm, valid for the proleptic
/// Gregorian calendar. Returns (year, month 1..12, day 1..31).
pub fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    (
        year + if month <= 2 { 1 } else { 0 },
        month as u32,
        day as u32,
    )
}

/// Split a Unix timestamp into local calendar fields.
pub fn local_fields(epoch_s: u32, tz_offset_min: i16) -> (i64, u32, u32, u32, u32) {
    let local = epoch_s as i64 + tz_offset_min as i64 * 60;
    let days = local.div_euclid(86_400);
    let seconds = local.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    (
        year,
        month,
        day,
        (seconds / 3600) as u32,
        ((seconds % 3600) / 60) as u32,
    )
}

/// "13:12" in local time.
pub fn fmt_hhmm(w: &mut impl Write, epoch_s: u32, tz_offset_min: i16) -> fmt::Result {
    let (_, _, _, hour, minute) = local_fields(epoch_s, tz_offset_min);
    write!(w, "{hour:02}:{minute:02}")
}

const MONTHS_ES: [&str; 12] = [
    "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
];

/// "13 dic" in local time.
pub fn fmt_date_short(w: &mut impl Write, epoch_s: u32, tz_offset_min: i16) -> fmt::Result {
    let (_, month, day, _, _) = local_fields(epoch_s, tz_offset_min);
    write!(w, "{day} {}", MONTHS_ES[(month as usize - 1).min(11)])
}

/// "13 dic 13:12" in local time.
pub fn fmt_datetime(w: &mut impl Write, epoch_s: u32, tz_offset_min: i16) -> fmt::Result {
    fmt_date_short(w, epoch_s, tz_offset_min)?;
    w.write_str(" ")?;
    fmt_hhmm(w, epoch_s, tz_offset_min)
}

/// "2026-12-13T17:12:00Z" in UTC.
pub fn fmt_iso8601(w: &mut impl Write, epoch_s: u32) -> fmt::Result {
    let (year, month, day, hour, minute) = local_fields(epoch_s, 0);
    let second = epoch_s % 60;
    write!(
        w,
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"
    )
}

/// Human relative time in Spanish: "ahora", "hace 5m", "ayer", "hace 3d".
pub fn fmt_ago(w: &mut impl Write, now_s: u32, then_s: u32) -> fmt::Result {
    if then_s == 0 || now_s == 0 {
        return w.write_str("sin hora");
    }
    let delta = now_s.saturating_sub(then_s);
    if delta < 60 {
        w.write_str("ahora")
    } else if delta < 3600 {
        write!(w, "hace {}m", delta / 60)
    } else if delta < 86_400 {
        write!(w, "hace {}h", delta / 3600)
    } else if delta < 172_800 {
        w.write_str("ayer")
    } else {
        write!(w, "hace {}d", delta / 86_400)
    }
}

#[cfg(test)]
mod tests {
    use std::string::String;

    use super::*;

    fn render(f: impl FnOnce(&mut String) -> fmt::Result) -> String {
        let mut out = String::new();
        f(&mut out).unwrap();
        out
    }

    #[test]
    fn fixed_formatting_rounds_and_keeps_sign() {
        assert_eq!(render(|w| fmt_fixed(w, 21.44, 1)), "21.4");
        assert_eq!(render(|w| fmt_fixed(w, 21.45, 1)), "21.5");
        assert_eq!(render(|w| fmt_fixed(w, -12.34, 1)), "-12.3");
        assert_eq!(render(|w| fmt_fixed(w, -0.04, 1)), "0.0");
        assert_eq!(render(|w| fmt_fixed(w, 1013.25, 1)), "1013.3");
    }

    #[test]
    fn epoch_and_dates_are_correct() {
        assert_eq!(render(|w| fmt_hhmm(w, 0, 0)), "00:00");
        assert_eq!(render(|w| fmt_date_short(w, 0, 0)), "1 ene");
        // 2026-12-13T17:12:00Z, Bolivia is UTC-4 => 13:12.
        let epoch = 1_797_181_920;
        assert_eq!(render(|w| fmt_hhmm(w, epoch, -240)), "13:12");
        assert_eq!(render(|w| fmt_date_short(w, epoch, -240)), "13 dic");
        assert_eq!(render(|w| fmt_iso8601(w, epoch)), "2026-12-13T17:12:00Z");
    }

    #[test]
    fn leap_day_is_handled() {
        // 2024-02-29T12:00:00Z
        let epoch = 1_709_208_000;
        assert_eq!(render(|w| fmt_date_short(w, epoch, 0)), "29 feb");
    }

    #[test]
    fn relative_time_is_human() {
        let now = 1_000_000;
        assert_eq!(render(|w| fmt_ago(w, now, now - 10)), "ahora");
        assert_eq!(render(|w| fmt_ago(w, now, now - 300)), "hace 5m");
        assert_eq!(render(|w| fmt_ago(w, now, now - 7200)), "hace 2h");
        assert_eq!(render(|w| fmt_ago(w, now, now - 90_000)), "ayer");
        assert_eq!(render(|w| fmt_ago(w, now, now - 300_000)), "hace 3d");
        assert_eq!(render(|w| fmt_ago(w, now, 0)), "sin hora");
    }
}
