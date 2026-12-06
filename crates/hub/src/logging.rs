//! Stdout logging: one line per event, `<ISO-8601 UTC> <LEVEL> <message>`.
//!
//! The Hub never logs frame text, payloads or session content; call sites only pass
//! connection ids, roles, frame types and op ids.

use std::fmt;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Whether log lines go to stderr; `dsh-remote-hub account ...` switches them there because
/// its stdout is JSON (machine output is never mixed with log text).
static TO_STDERR: AtomicBool = AtomicBool::new(false);

/// Send every later log line to stderr instead of stdout.
pub fn to_stderr() {
    TO_STDERR.store(true, Ordering::Relaxed);
}

#[macro_export]
macro_rules! log_info {
    ($($arg:tt)*) => {
        $crate::logging::log("INFO", format_args!($($arg)*))
    };
}

#[macro_export]
macro_rules! log_warn {
    ($($arg:tt)*) => {
        $crate::logging::log("WARN", format_args!($($arg)*))
    };
}

/// Write one line to stdout; a closed stdout is ignored rather than fatal. Silent in
/// unit tests, where the direct stdout write would bypass libtest's output capture.
pub fn log(level: &str, message: fmt::Arguments<'_>) {
    if cfg!(test) {
        return;
    }
    if TO_STDERR.load(Ordering::Relaxed) {
        let mut err = std::io::stderr().lock();
        let _ = writeln!(err, "{} {} {}", now_utc(), level, message);
        let _ = err.flush();
        return;
    }
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{} {} {}", now_utc(), level, message);
    let _ = out.flush();
}

/// Current time as `YYYY-MM-DDTHH:MM:SS.mmmZ`.
pub fn now_utc() -> String {
    format_utc(SystemTime::now())
}

fn format_utc(now: SystemTime) -> String {
    let since_epoch = now.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
    format_epoch(since_epoch.as_secs() as i64, since_epoch.subsec_millis())
}

fn format_epoch(secs: i64, millis: u32) -> String {
    let (days, secs_of_day) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        secs_of_day / 3_600,
        (secs_of_day / 60) % 60,
        secs_of_day % 60
    )
}

/// Days since 1970-01-01 to (year, month, day); Howard Hinnant's `civil_from_days`.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (if month <= 2 { year + 1 } else { year }, month as u32, day as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_epoch_like_iso8601_utc() {
        assert_eq!(format_epoch(0, 0), "1970-01-01T00:00:00.000Z");
        // 2026-11-28T08:26:06.620Z, cross-checked with DateTimeOffset in PowerShell.
        assert_eq!(format_epoch(1_795_854_366, 620), "2026-11-28T08:26:06.620Z");
        // Leap day 2024-02-29 (day 19_782).
        assert_eq!(format_epoch(19_782 * 86_400 + 12 * 3_600, 5), "2024-02-29T12:00:00.005Z");
        // End of 1999, which exercises the year rollover branch.
        assert_eq!(format_epoch(946_684_799, 999), "1999-12-31T23:59:59.999Z");
    }

    #[test]
    fn now_is_after_2020() {
        let now = now_utc();
        assert!(now.starts_with("20"), "unexpected timestamp {now}");
        assert!(now.ends_with('Z') && now.len() == 24);
    }
}
