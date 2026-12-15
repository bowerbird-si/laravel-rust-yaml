//! Pure-Rust YAML timestamp/datetime parsing and ISO-8601 formatting.
//!
//! Provenance: behaviour matches `Symfony\Component\Yaml\Inline` (`getTimestampRegex`,
//! `PARSE_DATETIME`, `dump` of `DateTimeInterface`) in `symfony/yaml` v8.2.1 (`MIT`).

use std::fmt;

use crate::error::{ParseError, ParseErrorKind};
use crate::value::YamlValue;

/// A parsed YAML date or timestamp with microsecond precision and fixed UTC offset.
///
/// Mirrors PHP's `DateTimeImmutable` returned when [`crate::ParseFlags::DATETIME`] is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct YamlDateTime {
    year: i32,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
    microsecond: u32,
    offset_seconds: i32,
}

impl YamlDateTime {
    /// Creates a new `YamlDateTime` after normalizing calendar rollover (matching PHP's
    /// `DateTimeImmutable`) and validating field ranges.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] with [`ParseErrorKind::InvalidDate`] when month, day, time, or
    /// timezone offset fields are out of valid bounds.
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        year: i32,
        month: u8,
        day: u8,
        hour: u8,
        minute: u8,
        second: u8,
        microsecond: u32,
        offset_seconds: i32,
    ) -> Result<Self, ParseError> {
        if !(1..=12).contains(&month)
            || !(1..=31).contains(&day)
            || hour > 23
            || minute > 59
            || second > 59
            || microsecond > 999_999
            || !(-86_340..=86_340).contains(&offset_seconds)
        {
            return Err(ParseError::new(
                ParseErrorKind::InvalidDate,
                "Invalid date/time components.",
                -1,
                None,
                None,
            ));
        }

        // PHP's DateTimeImmutable accepts day <= 31 for any month and rolls overflow days forward
        // (for example 2026-02-30 becomes 2026-03-02).
        let base_days = days_from_civil(year, month, 1) + i64::from(day - 1);
        let (norm_year, norm_month, norm_day) = civil_from_days(base_days);

        Ok(Self {
            year: norm_year,
            month: norm_month,
            day: norm_day,
            hour,
            minute,
            second,
            microsecond,
            offset_seconds,
        })
    }

    /// Returns `true` if `input` matches Symfony's YAML timestamp syntax (`Inline::getTimestampRegex()`).
    #[must_use]
    pub fn matches_timestamp_syntax(input: &str) -> bool {
        parse_timestamp_tokens(input).is_some()
    }

    /// Parses a YAML timestamp string assuming UTC when no timezone offset is supplied.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] with [`ParseErrorKind::InvalidDate`] if the syntax matches a YAML
    /// timestamp shape or is invalid.
    pub fn parse(input: &str) -> Result<Self, ParseError> {
        let Some(tokens) = parse_timestamp_tokens(input) else {
            return Err(ParseError::new(
                ParseErrorKind::InvalidDate,
                format!("The date \"{input}\" could not be parsed as it is an invalid date."),
                -1,
                Some(input.to_owned()),
                None,
            ));
        };

        if !(1..=12).contains(&tokens.month)
            || !(1..=31).contains(&tokens.day)
            || tokens.hour > 23
            || tokens.minute > 59
            || tokens.second > 59
            || tokens.tz_hour > 23
            || tokens.tz_minute > 59
        {
            return Err(ParseError::new(
                ParseErrorKind::InvalidDate,
                format!("The date \"{input}\" could not be parsed as it is an invalid date."),
                -1,
                Some(input.to_owned()),
                None,
            ));
        }

        let offset_seconds =
            tokens.tz_sign * (i32::from(tokens.tz_hour) * 3600 + i32::from(tokens.tz_minute) * 60);

        Self::from_parts(
            tokens.year,
            tokens.month,
            tokens.day,
            tokens.hour,
            tokens.minute,
            tokens.second,
            tokens.microsecond,
            offset_seconds,
        )
        .map_err(|_| {
            ParseError::new(
                ParseErrorKind::InvalidDate,
                format!("The date \"{input}\" could not be parsed as it is an invalid date."),
                -1,
                Some(input.to_owned()),
                None,
            )
        })
    }

    /// Returns the calendar year.
    #[must_use]
    pub const fn year(&self) -> i32 {
        self.year
    }

    /// Returns the calendar month (`1..=12`).
    #[must_use]
    pub const fn month(&self) -> u8 {
        self.month
    }

    /// Returns the day of month (`1..=31`).
    #[must_use]
    pub const fn day(&self) -> u8 {
        self.day
    }

    /// Returns the hour (`0..=23`).
    #[must_use]
    pub const fn hour(&self) -> u8 {
        self.hour
    }

    /// Returns the minute (`0..=59`).
    #[must_use]
    pub const fn minute(&self) -> u8 {
        self.minute
    }

    /// Returns the second (`0..=59`).
    #[must_use]
    pub const fn second(&self) -> u8 {
        self.second
    }

    /// Returns the microsecond component (`0..=999_999`).
    #[must_use]
    pub const fn microsecond(&self) -> u32 {
        self.microsecond
    }

    /// Returns the UTC offset in seconds (positive east of UTC, negative west of UTC).
    #[must_use]
    pub const fn offset_seconds(&self) -> i32 {
        self.offset_seconds
    }

    /// Returns the Unix timestamp in whole seconds (UTC).
    #[must_use]
    pub const fn unix_timestamp(&self) -> i64 {
        let days = days_from_civil(self.year, self.month, self.day);
        let local_secs =
            days * 86_400 + (self.hour as i64) * 3_600 + (self.minute as i64) * 60 + (self.second as i64);
        local_secs - (self.offset_seconds as i64)
    }

    /// Converts this timestamp into Symfony's default (non-`PARSE_DATETIME`) [`YamlValue`]:
    /// an integer Unix timestamp, or a float when fractional microseconds are non-zero.
    #[must_use]
    pub fn to_timestamp_value(&self) -> YamlValue {
        let secs = self.unix_timestamp();
        if self.microsecond != 0 {
            YamlValue::Float(secs as f64 + f64::from(self.microsecond) / 1e6)
        } else {
            YamlValue::Int(secs)
        }
    }

    /// Formats the datetime identically to `Symfony\Component\Yaml\Inline::dump` for
    /// `DateTimeInterface` (`c`, `Y-m-d\TH:i:s.vP`, or `Y-m-d\TH:i:s.uP`).
    #[must_use]
    pub fn to_iso8601(&self) -> String {
        let sign = if self.offset_seconds < 0 { '-' } else { '+' };
        let abs_offset = self.offset_seconds.unsigned_abs();
        let off_h = abs_offset / 3600;
        let off_m = (abs_offset % 3600) / 60;

        if self.microsecond == 0 {
            format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}{:02}:{:02}",
                self.year, self.month, self.day, self.hour, self.minute, self.second, sign, off_h, off_m,
            )
        } else {
            let micro_str = format!("{:06}", self.microsecond);
            let trimmed_len = micro_str.trim_end_matches('0').len();
            if trimmed_len < 4 {
                format!(
                    "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}{}{:02}:{:02}",
                    self.year,
                    self.month,
                    self.day,
                    self.hour,
                    self.minute,
                    self.second,
                    self.microsecond / 1000,
                    sign,
                    off_h,
                    off_m,
                )
            } else {
                format!(
                    "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:06}{}{:02}:{:02}",
                    self.year,
                    self.month,
                    self.day,
                    self.hour,
                    self.minute,
                    self.second,
                    self.microsecond,
                    sign,
                    off_h,
                    off_m,
                )
            }
        }
    }
}

impl fmt::Display for YamlDateTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_iso8601())
    }
}

struct TimestampTokens {
    year: i32,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
    microsecond: u32,
    tz_sign: i32,
    tz_hour: u8,
    tz_minute: u8,
}

fn parse_timestamp_tokens(input: &str) -> Option<TimestampTokens> {
    let b = input.as_bytes();
    let len = b.len();
    let mut i = 0;

    // 4-digit year
    if len < 8 {
        return None;
    }
    let year = parse_exact_digits(b, &mut i, 4)? as i32;
    if !consume_byte(b, &mut i, b'-') {
        return None;
    }
    let month = parse_1_or_2_digits(b, &mut i)?;
    if !consume_byte(b, &mut i, b'-') {
        return None;
    }
    let day = parse_1_or_2_digits(b, &mut i)?;

    if i == len {
        return Some(TimestampTokens {
            year,
            month,
            day,
            hour: 0,
            minute: 0,
            second: 0,
            microsecond: 0,
            tz_sign: 1,
            tz_hour: 0,
            tz_minute: 0,
        });
    }

    // Separator: [Tt] or [ \t]+
    match b[i] {
        b'T' | b't' => i += 1,
        b' ' | b'\t' => {
            while i < len && matches!(b[i], b' ' | b'\t') {
                i += 1;
            }
        }
        _ => return None,
    }

    let hour = parse_1_or_2_digits(b, &mut i)?;
    if !consume_byte(b, &mut i, b':') {
        return None;
    }
    let minute = parse_exact_digits(b, &mut i, 2)? as u8;
    if !consume_byte(b, &mut i, b':') {
        return None;
    }
    let second = parse_exact_digits(b, &mut i, 2)? as u8;

    let mut microsecond = 0u32;
    if i < len && b[i] == b'.' {
        i += 1;
        let frac_start = i;
        while i < len && b[i].is_ascii_digit() {
            i += 1;
        }
        let frac = &b[frac_start..i];
        let mut scale = 100_000u32;
        for &digit in frac.iter().take(6) {
            microsecond += u32::from(digit - b'0') * scale;
            scale /= 10;
        }
    }

    let mut tz_sign = 1i32;
    let mut tz_hour = 0u8;
    let mut tz_minute = 0u8;

    if i < len {
        // Optional spaces/tabs before timezone
        let ws_start = i;
        while i < len && matches!(b[i], b' ' | b'\t') {
            i += 1;
        }
        if i == len {
            // Trailing whitespace alone without tz is NOT matched by getTimestampRegex()
            // because the tz group is (?:[ \t]*(?P<tz>Z|...))?.
            if i != ws_start {
                return None;
            }
        } else if b[i] == b'Z' {
            i += 1;
        } else if matches!(b[i], b'+' | b'-') {
            tz_sign = if b[i] == b'-' { -1 } else { 1 };
            i += 1;
            tz_hour = parse_1_or_2_digits(b, &mut i)?;
            if i < len && b[i] == b':' {
                i += 1;
                tz_minute = parse_exact_digits(b, &mut i, 2)? as u8;
            }
        } else {
            return None;
        }
    }

    if i != len {
        return None;
    }

    Some(TimestampTokens {
        year,
        month,
        day,
        hour,
        minute,
        second,
        microsecond,
        tz_sign,
        tz_hour,
        tz_minute,
    })
}

fn consume_byte(b: &[u8], i: &mut usize, expected: u8) -> bool {
    if *i < b.len() && b[*i] == expected {
        *i += 1;
        true
    } else {
        false
    }
}

fn parse_exact_digits(b: &[u8], i: &mut usize, count: usize) -> Option<u32> {
    if *i + count > b.len() {
        return None;
    }
    let mut val = 0u32;
    for &ch in &b[*i..*i + count] {
        if !ch.is_ascii_digit() {
            return None;
        }
        val = val * 10 + u32::from(ch - b'0');
    }
    *i += count;
    Some(val)
}

fn parse_1_or_2_digits(b: &[u8], i: &mut usize) -> Option<u8> {
    if *i >= b.len() || !b[*i].is_ascii_digit() {
        return None;
    }
    let mut val = b[*i] - b'0';
    *i += 1;
    if *i < b.len() && b[*i].is_ascii_digit() {
        val = val * 10 + (b[*i] - b'0');
        *i += 1;
    }
    Some(val)
}

/// Howard Hinnant's civil-to-days algorithm (days since 1970-01-01).
const fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let y = (year as i64) - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let d = day as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

/// Howard Hinnant's days-to-civil algorithm (inverse of `days_from_civil`).
const fn civil_from_days(z: i64) -> (i32, u8, u8) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m as u8, d as u8)
}
