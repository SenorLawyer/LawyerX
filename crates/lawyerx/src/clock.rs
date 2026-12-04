//! Dates and times, on `jiff` (which replaced the unmaintained `chrono`). Small copyable types
//! with the few operations LawyerX needs: the local time now or at a moment, calendar dates
//! and their arithmetic, and strftime formatting (`%Y-%m-%d`, `%-d`, `%a`, `%p`, `%:z` ...).

use jiff::tz::{Offset, TimeZone};
use jiff::{Timestamp, ToSpan};

/// A moment and the UTC offset it is shown in (Windows' local time, or a custom zone).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Local {
    ts: Timestamp,
    /// Seconds east of UTC.
    offset: i32,
}

impl Local {
    pub fn now() -> Local {
        Local::at(Timestamp::now())
    }

    /// A moment in Windows' time zone.
    pub fn at(ts: Timestamp) -> Local {
        let offset = TimeZone::system().to_offset(ts).seconds();
        Local { ts, offset }
    }

    /// Milliseconds since 1970 (UTC) in local time; None out of range.
    pub fn from_millis(ms: i64) -> Option<Local> {
        Timestamp::from_millisecond(ms).ok().map(Local::at)
    }

    /// A wall-clock time in Windows' time zone (the earlier one when it occurs twice).
    #[cfg(test)]
    pub fn from_ymd_hms(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> Option<Local> {
        let dt = NaiveDate::from_ymd_opt(y, mo, d)?.and_hms_opt(h, mi, s)?;
        dt.0.to_zoned_datetime(TimeZone::system()).ok().map(|z| Local::at(z.timestamp()))
    }

    /// The same moment shown at a fixed offset from UTC.
    pub fn with_offset(self, seconds: i32) -> Local {
        Local { ts: self.ts, offset: seconds }
    }

    /// The same moment in UTC.
    pub fn utc(self) -> Local {
        self.with_offset(0)
    }

    fn zoned(&self) -> jiff::ZonedDateTime {
        let off = Offset::from_seconds(self.offset).unwrap_or(Offset::UTC);
        self.ts.to_zoned_datetime(TimeZone::fixed(off))
    }

    /// strftime, as chrono's `format` was used here (`%.3f` is the milliseconds).
    pub fn format(&self, f: &str) -> String {
        let millis = format!(".{:03}", self.timestamp_subsec_millis());
        let f = f.replace("%.3f", &millis.replace('%', "%%"));
        self.zoned().strftime(&f).to_string()
    }

    /// RFC 3339 with milliseconds and the offset (`2026-12-04T17:05:01.123+01:00`).
    pub fn rfc3339_millis(&self) -> String {
        self.format("%Y-%m-%dT%H:%M:%S%.3f%:z")
    }

    pub fn timestamp(&self) -> i64 {
        self.ts.as_second()
    }

    pub fn timestamp_millis(&self) -> i64 {
        self.ts.as_millisecond()
    }

    pub fn timestamp_subsec_millis(&self) -> u32 {
        self.ts.subsec_millisecond().unsigned_abs()
    }

    pub fn timestamp_subsec_nanos(&self) -> u32 {
        self.ts.subsec_nanosecond().unsigned_abs()
    }

    pub fn timestamp_nanos_opt(&self) -> Option<i64> {
        i64::try_from(self.ts.as_nanosecond()).ok()
    }

    /// Seconds east of UTC.
    pub fn offset_secs(&self) -> i32 {
        self.offset
    }

    pub fn naive_local(&self) -> NaiveDateTime {
        NaiveDateTime(self.zoned().datetime())
    }

    pub fn date_naive(&self) -> NaiveDate {
        NaiveDate(self.zoned().date())
    }
}

/// Windows' offset from UTC (seconds east) at a moment (seconds since 1970).
pub fn offset_at(secs: i64) -> i32 {
    Timestamp::from_second(secs).map(|t| TimeZone::system().to_offset(t).seconds()).unwrap_or(0)
}

/// A whole number of days, for date arithmetic (chrono's `Duration::days`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Duration(i64);

impl Duration {
    pub fn days(n: i64) -> Duration {
        Duration(n)
    }

    pub fn num_days(&self) -> i64 {
        self.0
    }
}

/// A number of calendar months.
#[derive(Clone, Copy, Debug)]
pub struct Months(u32);

impl Months {
    pub fn new(n: u32) -> Months {
        Months(n)
    }
}

/// A calendar date with no time or zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NaiveDate(jiff::civil::Date);

impl Default for NaiveDate {
    /// 1970-01-01, as chrono's.
    fn default() -> Self {
        NaiveDate(jiff::civil::Date::constant(1970, 1, 1))
    }
}

impl NaiveDate {
    pub fn from_ymd_opt(y: i32, m: u32, d: u32) -> Option<NaiveDate> {
        jiff::civil::Date::new(i16::try_from(y).ok()?, i8::try_from(m).ok()?, i8::try_from(d).ok()?).ok().map(NaiveDate)
    }

    pub fn year(&self) -> i32 {
        self.0.year() as i32
    }

    pub fn month(&self) -> u32 {
        self.0.month() as u32
    }

    #[cfg(test)]
    pub fn day(&self) -> u32 {
        self.0.day() as u32
    }

    /// 0 for January.
    pub fn month0(&self) -> u32 {
        self.month() - 1
    }

    /// Days since 1 January (0-based).
    pub fn ordinal0(&self) -> u32 {
        self.0.day_of_year() as u32 - 1
    }

    /// 0 for Sunday.
    pub fn days_from_sunday(&self) -> u32 {
        self.0.weekday().to_sunday_zero_offset() as u32
    }

    /// 0 for Monday.
    pub fn days_from_monday(&self) -> u32 {
        self.0.weekday().to_monday_zero_offset() as u32
    }

    #[cfg(test)]
    pub fn and_hms_opt(&self, h: u32, m: u32, s: u32) -> Option<NaiveDateTime> {
        let t = jiff::civil::Time::new(i8::try_from(h).ok()?, i8::try_from(m).ok()?, i8::try_from(s).ok()?, 0).ok()?;
        Some(NaiveDateTime(self.0.to_datetime(t)))
    }

    pub fn checked_add_months(self, m: Months) -> Option<NaiveDate> {
        self.0.checked_add((m.0 as i64).months()).ok().map(NaiveDate)
    }

    pub fn checked_sub_months(self, m: Months) -> Option<NaiveDate> {
        self.0.checked_sub((m.0 as i64).months()).ok().map(NaiveDate)
    }

    pub fn format(&self, f: &str) -> String {
        self.0.strftime(f).to_string()
    }
}

impl std::ops::Add<Duration> for NaiveDate {
    type Output = NaiveDate;
    fn add(self, d: Duration) -> NaiveDate {
        NaiveDate(self.0.checked_add(d.0.days()).unwrap_or(self.0))
    }
}

impl std::ops::Sub<Duration> for NaiveDate {
    type Output = NaiveDate;
    fn sub(self, d: Duration) -> NaiveDate {
        NaiveDate(self.0.checked_sub(d.0.days()).unwrap_or(self.0))
    }
}

impl std::ops::AddAssign<Duration> for NaiveDate {
    fn add_assign(&mut self, d: Duration) {
        *self = *self + d;
    }
}

impl std::ops::SubAssign<Duration> for NaiveDate {
    fn sub_assign(&mut self, d: Duration) {
        *self = *self - d;
    }
}

impl std::ops::Sub for NaiveDate {
    type Output = Duration;
    /// The days from `other` to `self`.
    fn sub(self, other: NaiveDate) -> Duration {
        Duration(self.0.since(other.0).map(|s| s.get_days() as i64).unwrap_or(0))
    }
}

/// A date and time of day with no zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NaiveDateTime(jiff::civil::DateTime);

impl Default for NaiveDateTime {
    fn default() -> Self {
        NaiveDateTime(jiff::civil::DateTime::constant(1970, 1, 1, 0, 0, 0, 0))
    }
}

impl NaiveDateTime {
    pub fn date(&self) -> NaiveDate {
        NaiveDate(self.0.date())
    }

    pub fn hour(&self) -> u32 {
        self.0.hour() as u32
    }
}

impl std::ops::Sub<Duration> for NaiveDateTime {
    type Output = NaiveDateTime;
    fn sub(self, d: Duration) -> NaiveDateTime {
        NaiveDateTime(self.0.checked_sub(d.0.days()).unwrap_or(self.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_arithmetic_match_what_chrono_gave() {
        let t = Local::now().with_offset(3600);
        let t = Local { ts: Timestamp::from_second(1_796_307_725).unwrap().checked_add(123.milliseconds()).unwrap(), ..t };
        // 2026-12-03 14:22:05.123 UTC, shown at +01:00.
        assert_eq!(t.format("%Y-%m-%d %H.%M.%S"), "2026-12-03 15.22.05");
        assert_eq!(t.format("%Y-%m-%d %H:%M:%S%.3f"), "2026-12-03 15:22:05.123");
        assert_eq!(t.format("%-d %b %Y, %a %-I:%M %p, %y"), "3 Dec 2026, Thu 3:22 PM, 26");
        assert_eq!(t.rfc3339_millis(), "2026-12-03T15:22:05.123+01:00");
        assert_eq!(t.utc().format("%H:%M %:z"), "14:22 +00:00");
        assert_eq!((t.timestamp(), t.timestamp_subsec_millis()), (1_796_307_725, 123));
        let d = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
        assert_eq!((d.year(), d.month(), d.day(), d.days_from_sunday(), d.days_from_monday(), d.ordinal0()), (2026, 12, 3, 4, 3, 336));
        assert_eq!(d + Duration::days(30), NaiveDate::from_ymd_opt(2027, 1, 2).unwrap());
        assert_eq!((d - NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()).num_days(), 336);
        assert_eq!(d.checked_sub_months(Months::new(12)), NaiveDate::from_ymd_opt(2025, 12, 3));
        assert_eq!(NaiveDate::from_ymd_opt(2026, 1, 31).unwrap().checked_add_months(Months::new(1)), NaiveDate::from_ymd_opt(2026, 2, 28));
        assert_eq!(d.format("%A, %B %-d, %Y"), "Thursday, December 3, 2026");
        assert!(NaiveDate::from_ymd_opt(2026, 2, 30).is_none());
        let dt = d.and_hms_opt(9, 5, 0).unwrap();
        assert_eq!((dt.hour(), dt.date(), (dt - Duration::days(7)).date()), (9, d, NaiveDate::from_ymd_opt(2026, 11, 26).unwrap()));
    }

    #[test]
    fn local_time_is_windows_time() {
        let now = Local::now();
        assert_eq!(now.offset_secs(), offset_at(now.timestamp()));
        let back = Local::from_millis(now.timestamp_millis()).unwrap();
        assert_eq!(back.format("%Y-%m-%d %H:%M:%S"), now.format("%Y-%m-%d %H:%M:%S"));
        let t = Local::from_ymd_hms(2026, 6, 15, 12, 0, 0).unwrap();
        assert_eq!(t.format("%Y-%m-%d %H:%M"), "2026-06-15 12:00");
    }
}
