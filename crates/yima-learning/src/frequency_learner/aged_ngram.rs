//! 场景模型的权威记录：每条二元或三元转移各有自己的分数和 UTC 日期。

use std::collections::BTreeMap;
use std::fmt::Write;

use super::decay::{COLD_DAYS, NGRAM_HALF_LIFE_DAYS};
use yima_core::sentence::{Context, MAX_USER_TRANSITIONS, SENTENCE_START, UserNgram};

const HEADER: &str = "# yima-scene-ngram-v2";
// 200,000 × 256 × 64 < u32::MAX，使 Core 的定点合计保持安全。
const SCALE: u32 = 64;
const MAX_EFFECTIVE_PER_ROW: f64 = 256.0;
const MAX_STORED: f64 = u32::MAX as f64;

type Key = (Option<String>, String, String);

#[derive(Clone, Copy, Debug)]
struct Record {
    count: f64,
    day: u64,
}

impl Record {
    fn effective(self, now: u64) -> f64 {
        self.count * (-(now.saturating_sub(self.day) as f64) / NGRAM_HALF_LIFE_DAYS).exp2()
    }

    fn units(self, now: u64) -> u32 {
        (self.effective(now).min(MAX_EFFECTIVE_PER_ROW) * f64::from(SCALE)).round() as u32
    }
}

#[derive(Debug)]
pub(super) struct AgedNgram {
    rows: BTreeMap<Key, Record>,
    model: UserNgram,
    today: u64,
}

impl Default for AgedNgram {
    fn default() -> Self {
        Self {
            rows: BTreeMap::new(),
            model: UserNgram::with_count_scale(SCALE),
            today: 0,
        }
    }
}

impl AgedNgram {
    pub(super) fn model(&self) -> Option<&UserNgram> {
        (!self.model.is_empty()).then_some(&self.model)
    }

    pub(super) fn refresh(&mut self, day: u64) -> bool {
        if day <= self.today {
            return false;
        }
        self.today = day;
        let before = self.rows.len();
        self.rows
            .retain(|_, record| day.saturating_sub(record.day) <= COLD_DAYS);
        self.rebuild();
        before != self.rows.len()
    }

    fn rebuild(&mut self) {
        let mut model = UserNgram::with_count_scale(SCALE);
        for ((earlier, previous, word), record) in &self.rows {
            let units = record.units(self.today);
            if units > 0 {
                model.set_scaled_transition(earlier.as_deref(), previous, word, units);
            }
        }
        self.model = model;
    }

    pub(super) fn change(&mut self, context: Context<'_>, word: &str, delta: f64) -> bool {
        let previous = context.previous.unwrap_or(SENTENCE_START);
        let mut changed = self.change_row(None, previous, word, delta);
        if context.previous.is_some() {
            changed |= self.change_row(
                Some(context.earlier.unwrap_or(SENTENCE_START)),
                previous,
                word,
                delta,
            );
        }
        changed
    }

    fn change_row(
        &mut self,
        earlier: Option<&str>,
        previous: &str,
        word: &str,
        delta: f64,
    ) -> bool {
        if !valid_token(word) || !valid_token(previous) || earlier.is_some_and(|s| !valid_token(s))
        {
            return false;
        }
        let key = (
            earlier.map(str::to_owned),
            previous.to_owned(),
            word.to_owned(),
        );
        let old = self
            .rows
            .get(&key)
            .map(|record| record.effective(self.today));
        if old.is_none() && (delta <= 0.0 || self.rows.len() >= MAX_USER_TRANSITIONS) {
            return false;
        }
        let count = (old.unwrap_or(0.0) + delta).clamp(0.0, MAX_STORED);
        let units = if count > 0.0 {
            let record = Record {
                count,
                day: self.today,
            };
            self.rows.insert(key, record);
            record.units(self.today)
        } else {
            self.rows.remove(&key);
            0
        };
        self.model
            .set_scaled_transition(earlier, previous, word, units);
        true
    }

    pub(super) fn forget_pair(&mut self, previous: &str, word: &str) -> bool {
        self.forget_where(|(_, p, w)| p == previous && w == word)
    }

    pub(super) fn forget_word(&mut self, word: &str) -> bool {
        self.forget_where(|(earlier, previous, text)| {
            earlier.as_deref() == Some(word) || previous == word || text == word
        })
    }

    fn forget_where(&mut self, predicate: impl Fn(&Key) -> bool) -> bool {
        let before = self.rows.len();
        self.rows.retain(|key, _| !predicate(key));
        if self.rows.len() == before {
            return false;
        }
        self.rebuild();
        true
    }

    /// 已迁移文件只认带版本头的新格式；旧格式只在新文件不存在时采用 mtime。
    pub(super) fn parse(source: &str, today: u64, legacy: Option<u64>) -> (Self, usize) {
        let mut table = Self {
            today,
            ..Self::default()
        };
        if legacy.is_none() && source.lines().next().map(str::trim) != Some(HEADER) {
            return (table, 1);
        }
        let mut skipped = 0;
        for line in super::data_lines(source) {
            let columns: Vec<_> = line.split('\t').collect();
            let parsed = match (legacy, columns.as_slice()) {
                (Some(day), [previous, word, count]) => old(None, previous, word, count, day),
                (Some(day), [earlier, previous, word, count]) => {
                    old(Some(earlier), previous, word, count, day)
                }
                (None, ["2", previous, word, count, day]) => new(None, previous, word, count, day),
                (None, ["3", earlier, previous, word, count, day]) => {
                    new(Some(earlier), previous, word, count, day)
                }
                _ => None,
            };
            let Some((key, mut record)) = parsed else {
                skipped += 1;
                continue;
            };
            record.day = record.day.min(today);
            if today.saturating_sub(record.day) > COLD_DAYS {
                continue;
            }
            if table.rows.len() >= MAX_USER_TRANSITIONS || table.rows.contains_key(&key) {
                skipped += 1;
                continue;
            }
            table.rows.insert(key, record);
        }
        table.rebuild();
        (table, skipped)
    }

    pub(super) fn to_tsv(&self) -> String {
        let mut out = format!("{HEADER}\n");
        for ((earlier, previous, word), record) in &self.rows {
            let Record { count, day } = record;
            if let Some(earlier) = earlier {
                let _ = writeln!(out, "3\t{earlier}\t{previous}\t{word}\t{count}\t{day}");
            } else {
                let _ = writeln!(out, "2\t{previous}\t{word}\t{count}\t{day}");
            }
        }
        out
    }
}

fn valid_token(token: &str) -> bool {
    !token.is_empty() && token.len() <= 256 && !token.chars().any(char::is_control)
}

fn old(
    earlier: Option<&str>,
    previous: &str,
    word: &str,
    count: &str,
    day: u64,
) -> Option<(Key, Record)> {
    row(
        earlier,
        previous,
        word,
        f64::from(count.parse::<u32>().ok()?),
        day,
    )
}

fn new(
    earlier: Option<&str>,
    previous: &str,
    word: &str,
    count: &str,
    day: &str,
) -> Option<(Key, Record)> {
    row(
        earlier,
        previous,
        word,
        count.parse().ok()?,
        day.parse().ok()?,
    )
}

fn row(
    earlier: Option<&str>,
    previous: &str,
    word: &str,
    count: f64,
    day: u64,
) -> Option<(Key, Record)> {
    (valid_token(previous)
        && valid_token(word)
        && earlier.is_none_or(valid_token)
        && count.is_finite()
        && count > 0.0
        && count <= MAX_STORED)
        .then(|| {
            (
                (
                    earlier.map(str::to_owned),
                    previous.to_owned(),
                    word.to_owned(),
                ),
                Record { count, day },
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_day_aging_does_not_refresh_unrelated_transition_or_round_away_counts() {
        let ctx = Context::after("此前");
        let mut table = AgedNgram::default();
        table.refresh(100);
        assert!(table.change(ctx, "旧词", 1.0));
        let key = (None, "此前".into(), "旧词".into());
        assert_eq!(table.rows[&key].units(100), 64);
        table.refresh(130);
        assert!(table.change(ctx, "新词", 1.0));
        assert_eq!(table.rows[&key].day, 100);
        assert_eq!(table.rows[&key].units(130), 32);
        let (loaded, skipped) = AgedNgram::parse(&table.to_tsv(), 160, None);
        assert_eq!(skipped, 0);
        assert_eq!(loaded.rows[&key].units(160), 16);
        let model = loaded.model().unwrap();
        let baseline = 0.1_f64.ln();
        let interpolation = yima_core::sentence::Interpolation::default();
        assert!(model.blend(ctx, "旧词", baseline, &interpolation) > baseline);
    }

    #[test]
    fn recording_again_ages_old_evidence_before_adding_more() {
        let ctx = Context::after("此前");
        let mut table = AgedNgram::default();
        table.refresh(100);
        table.change(ctx, "词", 2.0);
        table.refresh(130);
        table.change(ctx, "词", 1.0);
        let record = table.rows[&(None, "此前".into(), "词".into())];
        assert_eq!(record.day, 130);
        assert_eq!(record.count, 2.0);
        table.change(ctx, "词", -1.0);
        assert_eq!(table.model().unwrap().pair(Some("此前"), "词"), 1);
    }

    #[test]
    fn old_rows_migrate_once_and_unknown_version_does_not_fall_back() {
        let (legacy, skipped) = AgedNgram::parse("此前\t词\t4\n<s>\t此前\t词\t4\n", 100, Some(70));
        assert_eq!(skipped, 0);
        assert_eq!(legacy.model().unwrap().pair(Some("此前"), "词"), 2);
        let (migrated, skipped) = AgedNgram::parse(&legacy.to_tsv(), 130, None);
        assert_eq!(skipped, 0);
        assert_eq!(migrated.model().unwrap().triple(None, "此前", "词"), 1);
        assert!(
            AgedNgram::parse("# v3\n2\t此前\t词\t1\t90\n", 100, None)
                .0
                .model()
                .is_none()
        );
    }
}
