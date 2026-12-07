//! Pure Japanese calendar and bank business-day calculations.
//! Covers weekends, Japanese national holidays (including Happy Mondays,
//! equinoxes, substitute holidays, citizen's holidays), and year-end/New Year
//! bank holidays (Dec 31 through Jan 3).

use std::fmt;

/// Gregorian calendar date (`YYYY-MM-DD`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

/// Day of week (`0` = Sunday .. `6` = Saturday).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weekday {
    Sun = 0,
    Mon = 1,
    Tue = 2,
    Wed = 3,
    Thu = 4,
    Fri = 5,
    Sat = 6,
}

impl Date {
    /// Creates a validated calendar date.
    ///
    /// # Errors
    /// Returns an error message when the date does not exist on the Gregorian calendar.
    pub fn new(year: i32, month: u32, day: u32) -> Result<Self, String> {
        if !(1900..=2199).contains(&year) {
            return Err(format!("year out of supported range: {year}"));
        }
        if !(1..=12).contains(&month) {
            return Err(format!("invalid month: {month}"));
        }
        let max_day = days_in_month(year, month);
        if day < 1 || day > max_day {
            return Err(format!("invalid day {day} for {year:04}-{month:02}"));
        }
        Ok(Self { year, month, day })
    }

    /// Parses `YYYY-MM-DD`.
    ///
    /// # Errors
    /// Returns an error message when format or calendar bounds are invalid.
    pub fn parse(input: &str) -> Result<Self, String> {
        let bytes = input.as_bytes();
        if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
            return Err(format!("date must be YYYY-MM-DD: {input}"));
        }
        let year: i32 = input[0..4]
            .parse()
            .map_err(|_| format!("invalid year in date: {input}"))?;
        let month: u32 = input[5..7]
            .parse()
            .map_err(|_| format!("invalid month in date: {input}"))?;
        let day: u32 = input[8..10]
            .parse()
            .map_err(|_| format!("invalid day in date: {input}"))?;
        Self::new(year, month, day)
    }

    /// Parses the leading `YYYY-MM-DD` portion of a date or ISO-8601 timestamp.
    ///
    /// # Errors
    /// Returns an error message when the prefix is not a valid `YYYY-MM-DD`.
    pub fn parse_prefix(input: &str) -> Result<Self, String> {
        if input.len() < 10 {
            return Err(format!("timestamp/date too short: {input}"));
        }
        Self::parse(&input[..10])
    }

    /// Converts date to days since 1970-01-01 (Howard Hinnant's civil-to-days algorithm).
    #[must_use]
    pub fn to_days(self) -> i64 {
        let y = i64::from(self.year) - i64::from(self.month <= 2);
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let m = i64::from(self.month);
        let d = i64::from(self.day);
        let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// Converts days since 1970-01-01 back to a `Date`.
    #[must_use]
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn from_days(days: i64) -> Self {
        let z = days + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = mp + if mp < 10 { 3 } else { -9 };
        let year = y + i64::from(m <= 2);
        Self {
            year: year as i32,
            month: m as u32,
            day: d as u32,
        }
    }

    /// Adds signed days to this date.
    #[must_use]
    pub fn add_days(self, delta: i64) -> Self {
        Self::from_days(self.to_days() + delta)
    }

    /// Returns day of week.
    #[must_use]
    pub fn weekday(self) -> Weekday {
        // 1970-01-01 was Thursday (4).
        match (self.to_days() + 4).rem_euclid(7) {
            0 => Weekday::Sun,
            1 => Weekday::Mon,
            2 => Weekday::Tue,
            3 => Weekday::Wed,
            4 => Weekday::Thu,
            5 => Weekday::Fri,
            _ => Weekday::Sat,
        }
    }

    /// Returns whether this date is Saturday or Sunday.
    #[must_use]
    pub fn is_weekend(self) -> bool {
        matches!(self.weekday(), Weekday::Sat | Weekday::Sun)
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

#[must_use]
pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

#[must_use]
pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Clamps a billing day (`1..=28` or `31` = month end) into a real calendar date.
#[must_use]
pub fn clamp_day_of_month(year: i32, month: u32, day: u8) -> Date {
    let max = days_in_month(year, month);
    let clamped = if day >= 31 {
        max
    } else {
        u32::from(day).min(max).max(1)
    };
    Date {
        year,
        month,
        day: clamped,
    }
}

/// Returns the latest closing date strictly before `due_date`.
#[must_use]
pub fn previous_closing_date(due_date: Date, closing_day: u8) -> Date {
    let same_month = clamp_day_of_month(due_date.year, due_date.month, closing_day);
    if same_month < due_date {
        same_month
    } else {
        let (prev_y, prev_m) = if due_date.month == 1 {
            (due_date.year - 1, 12)
        } else {
            (due_date.year, due_date.month - 1)
        };
        clamp_day_of_month(prev_y, prev_m, closing_day)
    }
}

/// Vernal Equinox Day in March (valid for 1980..=2099).
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn vernal_equinox_day(year: i32) -> u32 {
    let y = f64::from(year - 1980);
    let day = (20.8431 + 0.242_194 * y).floor() - f64::from((year - 1980).div_euclid(4));
    day as u32
}

/// Autumnal Equinox Day in September (valid for 1980..=2099).
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn autumnal_equinox_day(year: i32) -> u32 {
    let y = f64::from(year - 1980);
    let day = (23.2488 + 0.242_194 * y).floor() - f64::from((year - 1980).div_euclid(4));
    day as u32
}

/// Returns the `nth` (1-indexed) Monday of `(year, month)`.
#[must_use]
fn nth_monday(year: i32, month: u32, nth: u32) -> u32 {
    let first = Date {
        year,
        month,
        day: 1,
    };
    let offset = (8 - first.weekday() as u32) % 7;
    1 + offset + 7 * (nth - 1)
}

/// Base Japanese statutory holidays before substitute/citizen's holidays.
#[must_use]
fn is_base_national_holiday(date: Date) -> bool {
    let y = date.year;
    match (date.month, date.day) {
        (1, 1) | (2 | 8, 11) | (2, 23) | (4, 29) | (5, 3..=5) | (11, 3 | 23) => true,
        (1, d) => d == nth_monday(y, 1, 2),
        (3, d) => d == vernal_equinox_day(y),
        (7, d) => d == nth_monday(y, 7, 3),
        (9, d) => d == nth_monday(y, 9, 3) || d == autumnal_equinox_day(y),
        (10, d) => d == nth_monday(y, 10, 2),
        _ => false,
    }
}

/// Returns true if `date` is a Japanese national holiday (国民の祝日),
/// including substitute holidays (振替休日) and citizen's holidays (国民の休日).
#[must_use]
pub fn is_japanese_national_holiday(date: Date) -> bool {
    if is_base_national_holiday(date) {
        return true;
    }
    // Substitute holiday (振替休日): walk backward through consecutive base holidays;
    // if any of them fell on Sunday, this first non-holiday day is a substitute holiday.
    let mut cursor = date.add_days(-1);
    while is_base_national_holiday(cursor) {
        if cursor.weekday() == Weekday::Sun {
            return true;
        }
        cursor = cursor.add_days(-1);
    }
    // Citizen's holiday (国民の休日): a non-Sunday weekday sandwiched between two base holidays.
    if date.weekday() != Weekday::Sun
        && is_base_national_holiday(date.add_days(-1))
        && is_base_national_holiday(date.add_days(1))
    {
        return true;
    }
    false
}

/// Returns true if Japanese banks are closed on `date`
/// (weekends, national holidays, and Dec 31 - Jan 3).
#[must_use]
pub fn is_bank_holiday(date: Date) -> bool {
    if date.is_weekend() {
        return true;
    }
    if (date.month == 12 && date.day == 31) || (date.month == 1 && (1..=3).contains(&date.day)) {
        return true;
    }
    is_japanese_national_holiday(date)
}

/// Shifts `date` forward to the next Japanese bank business day when `shift` is true.
#[must_use]
pub fn effective_business_day(date: Date, shift: bool) -> Date {
    if !shift {
        return date;
    }
    let mut d = date;
    while is_bank_holiday(d) {
        d = d.add_days(1);
    }
    d
}

/// Validates `HH:MM` (00:00..=23:59).
///
/// # Errors
/// Returns an error message when the time string is malformed.
pub fn validate_hhmm(input: &str) -> Result<(), String> {
    let bytes = input.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return Err(format!("time must be HH:MM: {input}"));
    }
    let hour: u32 = input[0..2]
        .parse()
        .map_err(|_| format!("invalid hour in time: {input}"))?;
    let minute: u32 = input[3..5]
        .parse()
        .map_err(|_| format!("invalid minute in time: {input}"))?;
    if hour > 23 || minute > 59 {
        return Err(format!("time out of range: {input}"));
    }
    Ok(())
}

/// Validates `YYYY-MM`.
///
/// # Errors
/// Returns an error message when the month string is malformed.
pub fn validate_year_month(input: &str) -> Result<(), String> {
    let bytes = input.as_bytes();
    if bytes.len() != 7 || bytes[4] != b'-' {
        return Err(format!("month must be YYYY-MM: {input}"));
    }
    let year: i32 = input[0..4]
        .parse()
        .map_err(|_| format!("invalid year in month: {input}"))?;
    let month: u32 = input[5..7]
        .parse()
        .map_err(|_| format!("invalid month in month: {input}"))?;
    if !(1900..=2199).contains(&year) || !(1..=12).contains(&month) {
        return Err(format!("month out of range: {input}"));
    }
    Ok(())
}

/// Computes the funding safety deadline (`YYYY-MM-DDTHH:MM`).
#[must_use]
pub fn funding_deadline(
    effective_date: Date,
    cutoff_days_before: i32,
    cutoff_time: &str,
) -> String {
    let deadline_date = effective_date.add_days(-i64::from(cutoff_days_before));
    format!("{deadline_date}T{cutoff_time}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_parse_and_roundtrip() {
        let d = Date::parse("2026-12-07").expect("valid date");
        assert_eq!(d.to_string(), "2026-12-07", "display roundtrip");
        assert_eq!(Date::from_days(d.to_days()), d, "days roundtrip");
        assert_eq!(d.weekday(), Weekday::Mon, "2026-12-07 is Monday");
        assert!(Date::parse("2024-02-29").is_ok(), "leap day 2024 is valid");
        assert!(Date::parse("2026-02-29").is_err(), "2026 is not leap year");
        assert!(Date::parse("2026-13-01").is_err(), "month 13 invalid");
        assert!(Date::parse("bad").is_err(), "malformed date invalid");
    }

    #[test]
    fn weekend_shifts_to_monday() {
        // 2026-12-05 is Saturday, 2026-12-06 is Sunday -> Monday 2026-12-07
        let sat = Date::parse("2026-12-05").unwrap();
        let sun = Date::parse("2026-12-06").unwrap();
        let mon = Date::parse("2026-12-07").unwrap();
        assert_eq!(
            effective_business_day(sat, true),
            mon,
            "Saturday shifts to Monday"
        );
        assert_eq!(
            effective_business_day(sun, true),
            mon,
            "Sunday shifts to Monday"
        );
        assert_eq!(
            effective_business_day(sat, false),
            sat,
            "no shift when disabled"
        );
    }

    #[test]
    fn golden_week_and_substitute_holiday_shift() {
        // 2026-05-03 (Sun: Constitution Day), 05-04 (Mon), 05-05 (Tue), 05-06 (Wed: substitute)
        // Next business day is Thursday 2026-05-07.
        let gw_start = Date::parse("2026-05-03").unwrap();
        let sub = Date::parse("2026-05-06").unwrap();
        assert!(
            is_japanese_national_holiday(sub),
            "2026-05-06 is substitute holiday"
        );
        assert_eq!(
            effective_business_day(gw_start, true),
            Date::parse("2026-05-07").unwrap(),
            "Golden Week shifts to May 7"
        );
    }

    #[test]
    fn silver_week_citizens_holiday_2026() {
        // 2026-09-21 (Mon: Respect for the Aged Day), 09-22 (Tue: Citizen's Holiday), 09-23 (Wed: Autumnal Equinox)
        let sep21 = Date::parse("2026-09-21").unwrap();
        let sep22 = Date::parse("2026-09-22").unwrap();
        let sep23 = Date::parse("2026-09-23").unwrap();
        assert!(is_japanese_national_holiday(sep21), "Sep 21 is holiday");
        assert!(
            is_japanese_national_holiday(sep22),
            "Sep 22 is citizen's holiday"
        );
        assert!(is_japanese_national_holiday(sep23), "Sep 23 is equinox");
        assert_eq!(
            effective_business_day(sep21, true),
            Date::parse("2026-09-24").unwrap(),
            "Silver Week shifts to Sep 24"
        );
    }

    #[test]
    fn year_end_new_year_bank_holidays_shift() {
        // 2026-12-31 (Thu) .. 2027-01-03 (Sun) are all bank holidays -> 2027-01-04 (Mon)
        let dec31 = Date::parse("2026-12-31").unwrap();
        let jan02 = Date::parse("2027-01-02").unwrap();
        let jan04 = Date::parse("2027-01-04").unwrap();
        assert!(is_bank_holiday(dec31), "Dec 31 is bank holiday");
        assert!(is_bank_holiday(jan02), "Jan 2 is bank holiday");
        assert_eq!(
            effective_business_day(dec31, true),
            jan04,
            "Dec 31 shifts past Jan 3 to Jan 4"
        );
    }

    #[test]
    fn funding_deadline_subtracts_cutoff_days() {
        let eff = Date::parse("2026-12-28").unwrap();
        assert_eq!(
            funding_deadline(eff, 1, "23:59"),
            "2026-12-27T23:59",
            "1 day before 23:59"
        );
        assert_eq!(
            funding_deadline(eff, 0, "19:00"),
            "2026-12-28T19:00",
            "same day 19:00"
        );
    }

    #[test]
    fn previous_closing_date_handles_month_end_and_mid_month() {
        // Close end-of-month (31), due 2026-03-27 -> closing date 2026-02-28
        assert_eq!(
            previous_closing_date(Date::parse("2026-03-27").unwrap(), 31),
            Date::parse("2026-02-28").unwrap(),
            "month-end closing resolves to Feb 28"
        );
        // Close 15th, due 2026-04-10 -> closing date 2026-03-15
        assert_eq!(
            previous_closing_date(Date::parse("2026-04-10").unwrap(), 15),
            Date::parse("2026-03-15").unwrap(),
            "15th closing before 10th due resolves to previous month"
        );
        // Close 15th, due 2026-04-27 -> closing date 2026-04-15
        assert_eq!(
            previous_closing_date(Date::parse("2026-04-27").unwrap(), 15),
            Date::parse("2026-04-15").unwrap(),
            "15th closing before 27th due resolves to same month"
        );
    }
}
