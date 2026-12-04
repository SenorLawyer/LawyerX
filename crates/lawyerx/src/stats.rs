//! The numbers behind ShareX's Stats window (ShareX.HistoryLib/Models/HistoryStats.cs) and
//! their text (StatsFormat in Views/StatsCharts.cs). Pure: dates come in, numbers come out.
//! Spec: docs/port/common-dialogs-spec.md section 8.

use crate::clock::{Duration, Months, NaiveDate, NaiveDateTime};
use lx_core::history::{Entry, MediaKind};
use std::collections::{BTreeMap, HashMap};

/// Images, recordings (videos and GIFs) and other files (HistoryStatsKind).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Image,
    Recording,
    Other,
}

/// What the hour chart counts (HistoryStatsFilter).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    Images,
    Recordings,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub images: i64,
    pub recordings: i64,
    pub other: i64,
}

impl Tally {
    pub fn total(&self) -> i64 {
        self.images + self.recordings + self.other
    }

    fn add(&mut self, k: Kind) {
        match k {
            Kind::Image => self.images += 1,
            Kind::Recording => self.recordings += 1,
            Kind::Other => self.other += 1,
        }
    }

    pub fn get(&self, f: Filter) -> i64 {
        match f {
            Filter::Images => self.images,
            Filter::Recordings => self.recordings,
            Filter::All => self.total(),
        }
    }

    pub fn of(&self, k: Kind) -> i64 {
        match k {
            Kind::Image => self.images,
            Kind::Recording => self.recordings,
            Kind::Other => self.other,
        }
    }
}

/// HistoryStats.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub today: NaiveDate,
    /// .NET's DayOfWeek: 0 is Sunday.
    pub first_dow: u32,
    pub total: Tally,
    pub daily: BTreeMap<NaiveDate, Tally>,
    pub hours: [Tally; 24],
    /// By .NET's DayOfWeek (Sunday first).
    pub weekdays: [Tally; 7],
    pub first_day: Option<NaiveDate>,
    pub apps: Vec<(String, i64)>,
    pub destinations: Vec<(String, i64)>,
    pub file_types: Vec<(String, i64)>,
    pub today_tally: Tally,
    pub past7: i64,
    pub previous7: i64,
    pub streak: i64,
    pub longest: i64,
    pub longest_end: Option<NaiveDate>,
    pub busiest: Option<NaiveDate>,
    pub busiest_count: i64,
}

const TOP: usize = 6;

fn ext_of(path: &str) -> String {
    std::path::Path::new(path).extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default()
}

/// FileHelpers.VideoFileExtensions.
const VIDEO_EXTS: [&str; 20] = ["mp4", "webm", "mkv", "avi", "vob", "ogv", "ogg", "mov", "qt", "wmv", "m4p", "m4v", "mpg", "mp2", "mpeg", "mpe", "mpv", "m2v", "flv", "f4v"];

/// HistoryStats.GetKind: video files and GIFs (GIF recordings are saved as images) are
/// recordings, image files are images, the rest other files. An entry without a file goes by
/// what it was.
pub fn kind_of(e: &Entry) -> Kind {
    let Some(path) = e.path.as_deref() else {
        return if e.kind == MediaKind::Image { Kind::Image } else { Kind::Other };
    };
    let ext = ext_of(path).to_ascii_lowercase();
    if VIDEO_EXTS.contains(&ext.as_str()) || ext == "gif" {
        Kind::Recording
    } else if crate::imageviewer::IMAGE_EXTS.contains(&ext.as_str()) {
        Kind::Image
    } else {
        Kind::Other
    }
}

/// HistoryStats.GetFileType: the extension in capitals, if it looks like one.
fn file_type(e: &Entry) -> Option<String> {
    let ext = ext_of(e.path.as_deref()?);
    (!ext.is_empty() && ext.chars().count() <= 6 && ext.chars().all(char::is_alphanumeric)).then(|| ext.to_uppercase())
}

fn add(counts: &mut HashMap<String, (String, i64)>, name: Option<&str>) {
    let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) else { return };
    // Counted case-insensitively under the first spelling seen.
    counts.entry(name.to_lowercase()).or_insert_with(|| (name.to_string(), 0)).1 += 1;
}

/// The top six, then the rest folded into one entry with no name (GetTopEntries).
fn top(counts: HashMap<String, (String, i64)>) -> Vec<(String, i64)> {
    let mut v: Vec<(String, i64)> = counts.into_values().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    if v.len() > TOP + 1 {
        let rest = v[TOP..].iter().map(|e| e.1).sum();
        v.truncate(TOP);
        v.push((String::new(), rest));
    }
    v
}

fn dow(d: NaiveDate) -> u32 {
    d.days_from_sunday()
}

impl Stats {
    /// HistoryStats.Calculate. `items` are (local time, entry); `host` is the uploader each was
    /// sent to, when known.
    pub fn calculate(items: &[(NaiveDateTime, &Entry, Option<&str>)], now: NaiveDateTime, first_dow: u32) -> Stats {
        let mut s = Stats { today: now.date(), first_dow, ..Default::default() };
        let (mut apps, mut hosts, mut types) = (HashMap::new(), HashMap::new(), HashMap::new());
        let (week_ago, two_weeks_ago) = (now - Duration::days(7), now - Duration::days(14));
        for (at, e, host) in items {
            let k = kind_of(e);
            let day = at.date();
            s.total.add(k);
            s.hours[at.hour() as usize].add(k);
            s.weekdays[dow(day) as usize].add(k);
            s.daily.entry(day).or_default().add(k);
            if *at <= now {
                if *at > week_ago {
                    s.past7 += 1;
                } else if *at > two_weeks_ago {
                    s.previous7 += 1;
                }
            }
            add(&mut apps, Some(e.app.as_str()));
            add(&mut hosts, *host);
            add(&mut types, file_type(e).as_deref());
        }
        s.first_day = s.daily.keys().next().copied();
        s.apps = top(apps);
        s.destinations = top(hosts);
        s.file_types = top(types);
        s.highlights();
        s
    }

    fn highlights(&mut self) {
        self.today_tally = self.day(self.today);
        let mut d = if self.today_tally.total() > 0 { self.today } else { self.today - Duration::days(1) };
        while self.day(d).total() > 0 {
            self.streak += 1;
            d -= Duration::days(1);
        }
        let mut run = 0;
        let mut previous: Option<NaiveDate> = None;
        for (&day, t) in &self.daily {
            let count = t.total();
            if count <= 0 {
                continue;
            }
            run = if run > 0 && previous.map(|p| p + Duration::days(1)) == Some(day) { run + 1 } else { 1 };
            previous = Some(day);
            if run > self.longest {
                self.longest = run;
                self.longest_end = Some(day);
            }
            if count > self.busiest_count {
                self.busiest_count = count;
                self.busiest = Some(day);
            }
        }
    }

    pub fn day(&self, d: NaiveDate) -> Tally {
        self.daily.get(&d).copied().unwrap_or_default()
    }

    pub fn days_counted(&self) -> i64 {
        self.first_day.map(|f| (self.today - f).num_days().max(0) + 1).unwrap_or(0)
    }

    pub fn count_days(&self, from: NaiveDate, to: NaiveDate, f: impl Fn(&Tally) -> bool) -> i64 {
        // A history that starts after today (a clock that was ahead) has no such days.
        if from > to {
            return 0;
        }
        self.daily.range(from..=to).filter(|(_, t)| f(t)).count() as i64
    }

    pub fn week_start(&self, d: NaiveDate) -> NaiveDate {
        let offset = (dow(d) + 7 - self.first_dow) % 7;
        d - Duration::days(offset as i64)
    }

    /// StatsHourChart.GetPeakHour: the first busiest hour.
    pub fn peak_hour(&self, f: Filter) -> Option<usize> {
        let mut peak = None;
        let mut max = 0;
        for (h, t) in self.hours.iter().enumerate() {
            if t.get(f) > max {
                max = t.get(f);
                peak = Some(h);
            }
        }
        peak
    }
}

/// The calendar's spans (StatsCalendar.PastYear / AllYears / a year).
pub const PAST_YEAR: i32 = 0;
pub const ALL_YEARS: i32 = -1;

/// StatsCalendar.GetRange.
pub fn range(s: &Stats, span: i32) -> Option<(NaiveDate, NaiveDate)> {
    let first = s.first_day?;
    let today = s.today;
    Some(match span {
        PAST_YEAR => (first.max(today.checked_sub_months(Months::new(12)).unwrap_or(today) + Duration::days(1)), today),
        ALL_YEARS => (first, today),
        y => (first.max(NaiveDate::from_ymd_opt(y, 1, 1)?), today.min(NaiveDate::from_ymd_opt(y, 12, 31)?)),
    })
}

// ---- StatsFormat ----

/// "N0": thousands grouped.
pub fn number(v: i64) -> String {
    let s = v.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if v < 0 { format!("-{out}") } else { out }
}

fn trim_decimal(v: f64) -> String {
    let s = format!("{v:.1}");
    s.strip_suffix(".0").map(str::to_string).unwrap_or(s)
}

/// A share with a decimal for the small ones and those just under 100 %.
pub fn share(value: i64, total: i64) -> String {
    if total <= 0 {
        return "0%".into();
    }
    let s = value as f64 * 100.0 / total as f64;
    if (s > 0.0 && s < 10.0) || (s > 99.0 && s < 100.0) { format!("{}%", trim_decimal(s)) } else { format!("{}%", s.round()) }
}

pub fn days(n: i64) -> String {
    if n == 1 { format!("{} day", number(n)) } else { format!("{} days", number(n)) }
}

/// "Dec 3, 2026" (the long date pattern with short month, without the weekday).
pub fn date(d: NaiveDate) -> String {
    d.format("%b %-d, %Y").to_string()
}

/// "Thu, Dec 3, 2026".
pub fn date_with_day(d: NaiveDate) -> String {
    d.format("%a, %b %-d, %Y").to_string()
}

/// "Thursday, December 3, 2026".
pub fn long_date_with_day(d: NaiveDate) -> String {
    d.format("%A, %B %-d, %Y").to_string()
}

pub fn hour(h: usize) -> String {
    format!("{:02}:00", h % 24)
}

pub fn hour_span(h: usize) -> String {
    format!("{}–{}", hour(h), hour(h + 1))
}

pub fn compact(v: f64) -> String {
    if v >= 1_000_000.0 {
        format!("{}M", trim_decimal(v / 1_000_000.0))
    } else if v >= 1000.0 {
        format!("{}k", trim_decimal(v / 1000.0))
    } else {
        format!("{}", v.round())
    }
}

pub fn series_name(k: Kind) -> &'static str {
    match k {
        Kind::Image => "Images",
        Kind::Recording => "Recordings",
        Kind::Other => "Other files",
    }
}

pub fn tally_tooltip(title: &str, t: &Tally) -> String {
    let mut s = title.to_string();
    if t.total() == 0 {
        s.push_str("\nnothing yet");
        return s;
    }
    s.push_str(&format!("\nTotal: {}", number(t.total())));
    for k in [Kind::Image, Kind::Recording, Kind::Other] {
        if t.of(k) > 0 {
            s.push_str(&format!("\n{}: {}", series_name(k), number(t.of(k))));
        }
    }
    s
}

/// "about 26 a day", or a week for the occasional user (SW.cs:405-411).
pub fn rate(total: i64, days: i64) -> String {
    let per_day = total as f64 / days.max(1) as f64;
    let r = |v: f64| if v >= 10.0 { number(v.round() as i64) } else { trim_decimal(v) };
    if per_day >= 1.0 { format!("about {} a day", r(per_day)) } else { format!("about {} a week", r(per_day * 7.0)) }
}

/// "Images 12 · Recordings 2" (SW.cs:413-425).
pub fn tally_summary(t: &Tally) -> String {
    if t.total() == 0 {
        return "nothing yet".into();
    }
    [Kind::Image, Kind::Recording, Kind::Other].iter().filter(|k| t.of(**k) > 0).map(|k| format!("{} {}", series_name(*k), number(t.of(*k)))).collect::<Vec<_>>().join(" · ")
}

/// The days Windows' locale starts its week on, as .NET's DayOfWeek (0 is Sunday).
pub fn first_day_of_week() -> u32 {
    // HKCU\Control Panel\International\iFirstDayOfWeek: 0 is Monday ... 6 is Sunday.
    lx_platform::os::wins::first_day_of_week().map(|d| (d + 1) % 7).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(app: &str, path: &str, kind: MediaKind) -> Entry {
        Entry { id: 0, created_ms: 0, kind, path: Some(path.into()), width: 1, height: 1, bytes: 1, app: app.into(), title: String::new(), text: String::new(), url: None, tags: vec![], pinned: false }
    }

    fn at(y: i32, m: u32, d: u32, h: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(h, 0, 0).unwrap()
    }

    #[test]
    fn counts_kinds_days_and_streaks() {
        let png = entry("Code", r"C:\a\x.png", MediaKind::Image);
        let mp4 = entry("chrome", r"C:\a\x.mp4", MediaKind::Video);
        let gif = entry("CODE", r"C:\a\x.gif", MediaKind::Gif);
        let txt = entry("notepad", r"C:\a\x.txt", MediaKind::Image);
        let items = vec![
            (at(2026, 12, 3, 9), &png, Some("Imgur")),
            (at(2026, 12, 3, 9), &mp4, None),
            (at(2026, 12, 2, 23), &gif, None),
            (at(2026, 12, 1, 10), &txt, Some("imgur")),
            (at(2026, 11, 20, 10), &png, None),
            (at(2026, 11, 19, 10), &png, None),
            (at(2026, 11, 18, 10), &png, None),
            (at(2026, 11, 17, 10), &png, None),
        ];
        let s = Stats::calculate(&items, at(2026, 12, 3, 12), 1);
        assert_eq!(s.total, Tally { images: 5, recordings: 2, other: 1 });
        assert_eq!(s.today_tally.total(), 2);
        assert_eq!(s.streak, 3);
        assert_eq!((s.longest, s.longest_end), (4, NaiveDate::from_ymd_opt(2026, 11, 20)));
        assert_eq!((s.busiest, s.busiest_count), (NaiveDate::from_ymd_opt(2026, 12, 3), 2));
        assert_eq!((s.past7, s.previous7), (4, 1));
        assert_eq!(s.hours[9].total(), 2);
        assert_eq!(s.apps[0], ("Code".to_string(), 6), "case-insensitive, first spelling");
        assert_eq!(s.destinations, vec![("Imgur".to_string(), 2)]);
        assert_eq!(s.file_types[0], ("PNG".to_string(), 5));
        assert_eq!(s.days_counted(), 17);
        assert_eq!(s.week_start(NaiveDate::from_ymd_opt(2026, 12, 3).unwrap()), NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(), "Monday first");
        assert_eq!(s.peak_hour(Filter::All), Some(10));
        assert_eq!(s.peak_hour(Filter::Recordings), Some(9));
        assert_eq!(range(&s, PAST_YEAR), Some((NaiveDate::from_ymd_opt(2026, 11, 17).unwrap(), s.today)));
        assert_eq!(range(&s, 2025), Some((NaiveDate::from_ymd_opt(2026, 11, 17).unwrap(), NaiveDate::from_ymd_opt(2025, 12, 31).unwrap())));
        assert_eq!(s.count_days(NaiveDate::from_ymd_opt(2026, 12, 9).unwrap(), s.today, |_| true), 0, "from after to");
    }

    #[test]
    fn the_rest_is_folded_into_one() {
        let es: Vec<Entry> = (0..9).map(|i| entry(&format!("app{i}"), "x.png", MediaKind::Image)).collect();
        let items: Vec<_> = es.iter().map(|e| (at(2026, 1, 1, 1), e, None)).collect();
        let s = Stats::calculate(&items, at(2026, 1, 2, 0), 0);
        assert_eq!(s.apps.len(), 7);
        assert_eq!(s.apps[6], (String::new(), 3));
        assert_eq!(s.apps[0].0, "app0", "ties by name");
    }

    #[test]
    fn formats() {
        assert_eq!(number(1_234_567), "1,234,567");
        assert_eq!(share(1, 3), "33%");
        assert_eq!(share(1, 30), "3.3%");
        assert_eq!(share(995, 1000), "99.5%");
        assert_eq!(share(0, 0), "0%");
        assert_eq!(days(1), "1 day");
        assert_eq!(rate(26, 1), "about 26 a day");
        assert_eq!(rate(3, 2), "about 1.5 a day");
        assert_eq!(rate(1, 10), "about 0.7 a week");
        assert_eq!(compact(1500.0), "1.5k");
        assert_eq!(compact(2_000_000.0), "2M");
        assert_eq!(hour_span(23), "23:00–00:00");
        let d = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
        assert_eq!((date(d), date_with_day(d), long_date_with_day(d)), ("Dec 3, 2026".into(), "Thu, Dec 3, 2026".into(), "Thursday, December 3, 2026".into()));
        assert_eq!(tally_summary(&Tally { images: 12, recordings: 2, other: 0 }), "Images 12 · Recordings 2");
        assert_eq!(tally_tooltip("09:00–10:00", &Tally { images: 1, recordings: 0, other: 0 }), "09:00–10:00\nTotal: 1\nImages: 1");
    }
}
