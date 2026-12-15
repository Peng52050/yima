//! 同日跨小时统计与坏行隔离。

use jiff::civil::{Date, DateTime};
use yima_core::Usage;

use super::{UsageStats, file};

#[test]
fn daily_rollup_keeps_each_hour_and_ignores_empty_records() {
    let mut stats = UsageStats::default();
    let morning: DateTime = "2026-12-04T08:30:00".parse().unwrap();
    let evening: DateTime = "2026-12-04T19:00:00".parse().unwrap();
    let count = Usage::of_text("甲乙");
    stats.record_at(morning, count);
    stats.record_at(morning, count);
    stats.record_at(evening, Usage::of_text("Hello"));
    stats.record_at(evening, Usage::default());
    assert_eq!(stats.hours_on(morning.date())[8].hanzi, 4);
    assert_eq!(stats.hours_on(morning.date())[19].english_words, 1);
    assert_eq!(stats.summary_on(morning.date()).today.commits, 3);
}

#[test]
fn reader_accumulates_duplicate_hours_and_rejects_invalid_hour() {
    let date: Date = "2026-12-04".parse().unwrap();
    let usage = Usage::of_text("甲");
    let input = format!(
        "{}broken\n{}{}{}",
        file::HEADER,
        file::hour_line(date, 7, &usage),
        file::hour_line(date, 7, &usage),
        file::hour_line(date, 24, &usage)
    );
    let (hours, rows) = file::parse_hours(&input);
    assert_eq!(rows, 2);
    assert_eq!(hours.len(), 1);
    assert_eq!(hours[&(date, 7)], usage + usage);
}
