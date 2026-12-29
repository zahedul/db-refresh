use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::constants::{
    DAYS_PER_MONTH, DAYS_PER_YEAR, MONTH_NAMES, SECONDS_PER_DAY, SECONDS_PER_HOUR,
    SECONDS_PER_MINUTE, SIZE_STEP, SIZE_UNITS,
};
use aws_sdk_s3::primitives::{DateTime, DateTimeFormat};

pub fn format_size(size_bytes: u64) -> String {
    let mut value = size_bytes as f64;
    let mut unit_index = 0;

    while value >= SIZE_STEP && unit_index < SIZE_UNITS.len() - 1 {
        value /= SIZE_STEP;
        unit_index += 1;
    }

    if unit_index == 0 {
        return format!("{size_bytes} B");
    }
    format!("{value:.1} {}", SIZE_UNITS[unit_index])
}

/// `12431` -> `"12,431"`
pub fn format_count(count: usize) -> String {
    let digits = count.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

pub fn format_speed(bytes_per_second: f64) -> String {
    format!("{}/s", format_size(bytes_per_second as u64))
}

/// `18s`, `2m 05s`, `1h 02m`
pub fn format_duration(duration: Duration) -> String {
    let total_seconds = duration.as_secs();
    let (hours, minutes, seconds) = (
        total_seconds / 3600,
        (total_seconds % 3600) / 60,
        total_seconds % 60,
    );

    if hours > 0 {
        return format!("{hours}h {minutes:02}m");
    }
    if minutes > 0 {
        return format!("{minutes}m {seconds:02}s");
    }
    format!("{seconds}s")
}

/// `"just now"`, `"5m ago"`, `"6h ago"`, `"2d ago"`, `"3mo ago"`, `"1y ago"`
pub fn format_relative_age(epoch_secs: i64, now_epoch_secs: i64) -> String {
    let age_secs = (now_epoch_secs - epoch_secs).max(0);

    if age_secs < SECONDS_PER_MINUTE {
        return "just now".to_string();
    }
    if age_secs < SECONDS_PER_HOUR {
        return format!("{}m ago", age_secs / SECONDS_PER_MINUTE);
    }
    if age_secs < SECONDS_PER_DAY {
        return format!("{}h ago", age_secs / SECONDS_PER_HOUR);
    }
    let age_days = age_secs / SECONDS_PER_DAY;
    if age_days < DAYS_PER_MONTH {
        return format!("{age_days}d ago");
    }
    if age_days < DAYS_PER_YEAR {
        return format!("{}mo ago", age_days / DAYS_PER_MONTH);
    }
    format!("{}y ago", age_days / DAYS_PER_YEAR)
}

pub fn read_current_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since_epoch| since_epoch.as_secs() as i64)
        .unwrap_or(0)
}

/// `1763611396` -> `"2025-11-20 04:03 UTC"`
pub fn format_utc_timestamp(epoch_secs: i64) -> String {
    let Ok(iso_timestamp) = DateTime::from_secs(epoch_secs).fmt(DateTimeFormat::DateTime) else {
        return epoch_secs.to_string();
    };
    // ISO form is `2025-11-20T04:03:16Z`; keep date + hours:minutes.
    let date_and_minutes = iso_timestamp.get(..16).unwrap_or(&iso_timestamp);
    format!("{} UTC", date_and_minutes.replacen('T', " ", 1))
}

/// `"20 Nov, 04:03"` (UTC), with the year when it is not the current one.
pub fn format_backup_time(epoch_secs: i64, now_epoch_secs: i64) -> String {
    let timestamp = format_utc_timestamp(epoch_secs);
    let current_year = format_utc_timestamp(now_epoch_secs)
        .get(..4)
        .map(str::to_string);
    let month_name = timestamp
        .get(5..7)
        .and_then(|month| month.parse::<usize>().ok())
        .and_then(|month| MONTH_NAMES.get(month.checked_sub(1)?));
    let (Some(year), Some(month), Some(day), Some(time)) = (
        timestamp.get(..4),
        month_name,
        timestamp.get(8..10),
        timestamp.get(11..16),
    ) else {
        return timestamp;
    };
    let day = day.trim_start_matches('0');
    if current_year.as_deref() == Some(year) {
        return format!("{day} {month}, {time}");
    }
    format!("{day} {month} {year}, {time}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_size_picks_readable_unit() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(999), "999 B");
        assert_eq!(format_size(1_500), "1.5 KB");
        assert_eq!(format_size(947_541_969), "947.5 MB");
        assert_eq!(format_size(1_315_670_014), "1.3 GB");
    }

    #[test]
    fn format_duration_picks_largest_units() {
        assert_eq!(format_duration(Duration::from_secs(18)), "18s");
        assert_eq!(format_duration(Duration::from_secs(125)), "2m 05s");
        assert_eq!(format_duration(Duration::from_secs(3720)), "1h 02m");
    }

    #[test]
    fn format_relative_age_uses_coarsest_unit() {
        let now = 1_763_611_396;
        assert_eq!(format_relative_age(now - 10, now), "just now");
        assert_eq!(format_relative_age(now - 5 * 60, now), "5m ago");
        assert_eq!(format_relative_age(now - 6 * 3600, now), "6h ago");
        assert_eq!(format_relative_age(now - 2 * 86_400, now), "2d ago");
        assert_eq!(format_relative_age(now - 95 * 86_400, now), "3mo ago");
        assert_eq!(format_relative_age(now - 400 * 86_400, now), "1y ago");
        // A clock slightly behind S3 must not show a negative age.
        assert_eq!(format_relative_age(now + 30, now), "just now");
    }

    #[test]
    fn format_count_groups_thousands() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(5_000), "5,000");
        assert_eq!(format_count(12_431), "12,431");
        assert_eq!(format_count(1_234_567), "1,234,567");
    }

    #[test]
    fn format_speed_appends_per_second() {
        assert_eq!(format_speed(48_200_000.0), "48.2 MB/s");
    }

    #[test]
    fn format_utc_timestamp_shows_date_and_minutes() {
        assert_eq!(format_utc_timestamp(0), "1970-01-01 00:00 UTC");
        assert_eq!(format_utc_timestamp(1_763_611_396), "2025-11-20 04:03 UTC");
    }

    #[test]
    fn backup_time_names_the_month_and_other_years() {
        let backed_up = 1_763_611_396;
        assert_eq!(format_backup_time(backed_up, backed_up), "20 Nov, 04:03");
        assert_eq!(
            format_backup_time(backed_up, backed_up + 365 * 86_400),
            "20 Nov 2025, 04:03"
        );
        assert_eq!(format_backup_time(0, backed_up), "1 Jan 1970, 00:00");
    }
}
