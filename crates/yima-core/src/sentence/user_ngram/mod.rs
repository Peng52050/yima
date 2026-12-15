use foldhash::{HashMap, HashMapExt};

use super::{Context, Interpolation, MAX_USER_TRANSITIONS, SENTENCE_START};

/// 个人 n-gram：用户上屏过的词序列计数（二元 + 三元），随上屏在线更新，进整句转换与词级排序的打分。
///
/// 二元只存 (前词, 后词) 计数：每个上屏的词都带着前词（句首用 [`SENTENCE_START`]），
/// 所以一个词的出现次数就是以它为后词的计数之和，无须另存一元表。
/// 三元存 (前二词, 前词, 后词) 计数，句首词不记三元（与二元重复）。
/// 持久化格式是 TSV：三列 `前词\t后词\t次数` 是二元，四列 `前二词\t前词\t后词\t次数` 是三元；文件读写在 learning crate，这里只做解析与序列化。
#[derive(Debug, Default, Clone)]
pub struct UserNgram {
    /// 有效计数的定点刻度；旧表默认按一份选择一个单位。
    count_scale: u32,

    /// 前词 → (后词 → 次数)。
    pairs: HashMap<String, HashMap<String, u32>>,

    /// 前词 → 以它为前词的总次数（`pairs[v]` 的和），算二元条件概率的分母。
    context_totals: HashMap<String, u32>,

    /// 词 → 出现次数（以它为后词的计数之和）。
    word_counts: HashMap<String, u32>,

    /// 所有二元计数之和（不含句首标记作为后词的情况，它不会出现在后词位置）。
    total: u64,

    /// 前二词 → (前词 → (后词 → 次数))。
    triples: HashMap<String, HashMap<String, HashMap<String, u32>>>,

    /// 前二词 → (前词 → 这对上文的总次数)，算三元条件概率的分母。
    triple_totals: HashMap<String, HashMap<String, u32>>,
}

impl UserNgram {
    /// 用定点单位装配带日期的计数投影。永久表的格式仍由学习器负责。
    pub fn with_count_scale(scale: u32) -> Self {
        Self {
            count_scale: scale.max(1),
            ..Self::default()
        }
    }

    fn scale(&self) -> f64 {
        f64::from(self.count_scale.max(1))
    }

    fn public_count(&self, units: u32) -> u32 {
        (f64::from(units) / self.scale()).round() as u32
    }

    /// 替换一条二元或三元转移的定点单位，维护插值所需的合计。
    /// 调用方负责限制单条单位和条数，使任一行的合计不溢出。
    pub fn set_scaled_transition(
        &mut self,
        earlier: Option<&str>,
        previous: &str,
        word: &str,
        units: u32,
    ) {
        if let Some(earlier) = earlier {
            let body = self.triples.entry(earlier.to_owned()).or_default();
            let row = body.entry(previous.to_owned()).or_default();
            let old = replace_units(row, word, units);
            if row.is_empty() {
                body.remove(previous);
            }
            if body.is_empty() {
                self.triples.remove(earlier);
            }
            let totals = self.triple_totals.entry(earlier.to_owned()).or_default();
            adjust_units(totals, previous, old, units);
            if totals.is_empty() {
                self.triple_totals.remove(earlier);
            }
            return;
        }
        let row = self.pairs.entry(previous.to_owned()).or_default();
        let old = replace_units(row, word, units);
        if row.is_empty() {
            self.pairs.remove(previous);
        }
        adjust_units(&mut self.context_totals, previous, old, units);
        adjust_units(&mut self.word_counts, word, old, units);
        self.total = self.total.saturating_sub(u64::from(old)) + u64::from(units);
    }

    /// 查询二元转移 `(previous, word)` 的当前有效计数。
    pub fn transition_weight(&self, previous: &str, word: &str) -> u32 {
        self.public_count(self.raw_pair(Some(previous), word))
    }

    /// 记一次转移。超过上限时把所有计数减半，忘掉久远的偏好。
    pub fn record(&mut self, context: Context<'_>, word: &str) {
        self.record_times(context, word, 1);
    }

    /// 按经过天数与半衰期（如 30 天）对全部二元/三元转移计数执行指数衰减（`count * 2^(-days/half_life)`）。
    pub fn apply_time_decay(&mut self, elapsed_days: u64, half_life_days: f64) {
        if elapsed_days == 0 || half_life_days <= 0.0 {
            return;
        }
        let factor = (-(elapsed_days as f64) / half_life_days).exp2();
        self.context_totals.clear();
        self.word_counts.clear();
        self.total = 0;
        self.pairs.retain(|prev, nexts| {
            nexts.retain(|word, count| {
                let decayed = (f64::from(*count) * factor).round() as u32;
                if decayed == 0 {
                    return false;
                }
                *count = decayed;
                *self.context_totals.entry(prev.clone()).or_default() += decayed;
                *self.word_counts.entry(word.clone()).or_default() += decayed;
                self.total += u64::from(decayed);
                true
            });
            !nexts.is_empty()
        });
        self.triple_totals.clear();
        self.triples.retain(|earlier, prevs| {
            prevs.retain(|prev, nexts| {
                nexts.retain(|_, count| {
                    let decayed = (f64::from(*count) * factor).round() as u32;
                    if decayed == 0 {
                        return false;
                    }
                    *count = decayed;
                    *self
                        .triple_totals
                        .entry(earlier.clone())
                        .or_default()
                        .entry(prev.clone())
                        .or_default() += decayed;
                    true
                });
                !nexts.is_empty()
            });
            !prevs.is_empty()
        });
    }

    /// 一次记 `times` 份：用户自己点选的转移比整句路径里顺带的更可信，Engine 给它记双份。
    pub fn record_times(&mut self, context: Context<'_>, word: &str, times: u32) {
        if word.is_empty() || times == 0 {
            return;
        }
        let previous = context.previous.unwrap_or(SENTENCE_START);
        *self
            .pairs
            .entry(previous.to_owned())
            .or_default()
            .entry(word.to_owned())
            .or_default() += times;
        *self.context_totals.entry(previous.to_owned()).or_default() += times;
        *self.word_counts.entry(word.to_owned()).or_default() += times;
        self.total += u64::from(times);
        if let Some(previous) = context.previous {
            let earlier = context.earlier.unwrap_or(SENTENCE_START);
            *self
                .triples
                .entry(earlier.to_owned())
                .or_default()
                .entry(previous.to_owned())
                .or_default()
                .entry(word.to_owned())
                .or_default() += times;
            *self
                .triple_totals
                .entry(earlier.to_owned())
                .or_default()
                .entry(previous.to_owned())
                .or_default() += times;
        }
        if self.transition_count() > MAX_USER_TRANSITIONS {
            self.decay();
        }
    }

    /// 退回 `times` 份转移（用户撤销了刚才的上屏）：减到零就删掉，没记过的不动。
    pub fn unrecord(&mut self, context: Context<'_>, word: &str, times: u32) {
        let previous = context.previous.unwrap_or(SENTENCE_START);
        if let Some(next) = self.pairs.get_mut(previous) {
            let removed = remove_times(next, word, times);
            if next.is_empty() {
                self.pairs.remove(previous);
            }
            decrement(&mut self.context_totals, previous, removed);
            decrement(&mut self.word_counts, word, removed);
            self.total = self.total.saturating_sub(u64::from(removed));
        }
        let Some(previous) = context.previous else {
            return;
        };
        let earlier = context.earlier.unwrap_or(SENTENCE_START);
        let Some(by_previous) = self.triples.get_mut(earlier) else {
            return;
        };
        let Some(next) = by_previous.get_mut(previous) else {
            return;
        };
        let removed = remove_times(next, word, times);
        if next.is_empty() {
            by_previous.remove(previous);
        }
        if by_previous.is_empty() {
            self.triples.remove(earlier);
        }
        if let Some(totals) = self.triple_totals.get_mut(earlier) {
            decrement(totals, previous, removed);
            if totals.is_empty() {
                self.triple_totals.remove(earlier);
            }
        }
    }

    /// 忘掉一个词：删掉它在任何位置出现的全部转移，重算各项合计。返回删掉的二元计数总和。
    pub fn forget_word(&mut self, word: &str) -> u32 {
        let mut removed = 0u32;
        if let Some(next) = self.pairs.remove(word) {
            for (following, count) in next {
                removed += count;
                decrement(&mut self.word_counts, &following, count);
            }
            self.context_totals.remove(word);
        }
        let mut emptied = Vec::new();
        for (previous, next) in &mut self.pairs {
            if let Some(count) = next.remove(word) {
                removed += count;
                decrement(&mut self.context_totals, previous, count);
                if next.is_empty() {
                    emptied.push(previous.clone());
                }
            }
        }
        for previous in emptied {
            self.pairs.remove(&previous);
        }
        self.word_counts.remove(word);
        self.total = self.total.saturating_sub(u64::from(removed));
        self.forget_word_in_triples(word);
        removed
    }

    /// 忘掉 `previous` 后面接 `word` 这一对：二元计数与任何前二词下的 (`previous`, `word`) 三元条目都删掉。返回删掉的二元计数。
    pub fn forget_pair(&mut self, previous: &str, word: &str) -> u32 {
        let removed = self
            .pairs
            .get_mut(previous)
            .map_or(0, |next| remove_times(next, word, u32::MAX));
        if self.pairs.get(previous).is_some_and(HashMap::is_empty) {
            self.pairs.remove(previous);
        }
        decrement(&mut self.context_totals, previous, removed);
        decrement(&mut self.word_counts, word, removed);
        self.total = self.total.saturating_sub(u64::from(removed));
        let mut emptied = Vec::new();
        for (earlier, by_previous) in &mut self.triples {
            let Some(next) = by_previous.get_mut(previous) else {
                continue;
            };
            let count = remove_times(next, word, u32::MAX);
            if next.is_empty() {
                by_previous.remove(previous);
            }
            if let Some(totals) = self.triple_totals.get_mut(earlier) {
                decrement(totals, previous, count);
            }
            if by_previous.is_empty() {
                emptied.push(earlier.clone());
            }
        }
        for earlier in emptied {
            self.triples.remove(&earlier);
            self.triple_totals.remove(&earlier);
        }
        removed
    }

    /// 三元表里删掉 `word` 作为前二词、前词、后词的全部条目。
    fn forget_word_in_triples(&mut self, word: &str) {
        self.triples.remove(word);
        self.triple_totals.remove(word);
        let mut emptied = Vec::new();
        for (earlier, by_previous) in &mut self.triples {
            by_previous.remove(word);
            let totals = self.triple_totals.entry(earlier.clone()).or_default();
            totals.remove(word);
            let mut cleared = Vec::new();
            for (previous, next) in by_previous.iter_mut() {
                if let Some(count) = next.remove(word) {
                    decrement(totals, previous, count);
                    if next.is_empty() {
                        cleared.push(previous.clone());
                    }
                }
            }
            for previous in cleared {
                by_previous.remove(&previous);
            }
            if by_previous.is_empty() {
                emptied.push(earlier.clone());
            }
        }
        for earlier in emptied {
            self.triples.remove(&earlier);
            self.triple_totals.remove(&earlier);
        }
    }

    /// 词的出现次数。
    pub fn count(&self, word: &str) -> u32 {
        self.public_count(self.word_counts.get(word).copied().unwrap_or(0))
    }

    /// `word` 紧跟在 `previous` 之后的次数。
    pub fn pair(&self, previous: Option<&str>, word: &str) -> u32 {
        self.public_count(self.raw_pair(previous, word))
    }

    fn raw_pair(&self, previous: Option<&str>, word: &str) -> u32 {
        self.pairs
            .get(previous.unwrap_or(SENTENCE_START))
            .and_then(|next| next.get(word))
            .copied()
            .unwrap_or(0)
    }

    /// `word` 跟在 `earlier previous` 之后的次数（`earlier` 为 `None` 是句首标记）。
    pub fn triple(&self, earlier: Option<&str>, previous: &str, word: &str) -> u32 {
        self.public_count(
            self.triples
                .get(earlier.unwrap_or(SENTENCE_START))
                .and_then(|by_previous| by_previous.get(previous))
                .and_then(|next| next.get(word))
                .copied()
                .unwrap_or(0),
        )
    }

    /// 用户在 `previous` 后面接过的词与次数，次数多的在前、同次数按字排。
    pub fn successors(&self, previous: &str) -> Vec<(&str, u32)> {
        let mut next: Vec<(&str, u32)> = self
            .pairs
            .get(previous)
            .map(|next| {
                next.iter()
                    .map(|(word, &times)| (word.as_str(), self.public_count(times)))
                    .filter(|(_, times)| *times != 0)
                    .collect()
            })
            .unwrap_or_default();
        next.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        next
    }

    /// 不同的 (前词, 后词) 对数。
    pub fn pair_count(&self) -> usize {
        self.pairs.values().map(HashMap::len).sum()
    }

    /// 不同的 (前二词, 前词, 后词) 条数。
    pub fn triple_count(&self) -> usize {
        self.triples
            .values()
            .flat_map(HashMap::values)
            .map(HashMap::len)
            .sum()
    }

    /// 二元与三元条目总数，决定什么时候减半。
    pub fn transition_count(&self) -> usize {
        self.pair_count() + self.triple_count()
    }

    pub fn is_empty(&self) -> bool {
        self.total == 0
    }

    /// 把静态模型给出的 `log P(word | previous)` 与个人概率插值后返回。
    ///
    /// 个人二元 P₂ = λ·c(v,w)/c(v) + (1-λ)·c(w)/N；这对上文 (u,v) 见过时再套一层绝对折扣的三元：
    /// P₃ = max(c(u,v,w) − D, 0)/c(u,v) + D·N₁₊(u,v,·)/c(u,v)·P₂，没见过的接续只拿回退的份额。
    /// 插值权重 μ = c(v)/(c(v)+K)，封顶 `max_confidence`：见过这个前词越多越信个人数据，但永远压不死静态模型。
    /// λ、K、封顶、三元折扣 D 都来自 `interpolation`（缺省是本模块的常数）。前词从没见过时（句首用句首标记）原样返回。
    pub fn blend(
        &self,
        context: Context<'_>,
        word: &str,
        base_log_prob: f64,
        interpolation: &Interpolation,
    ) -> f64 {
        if self.total == 0 {
            return base_log_prob;
        }
        let previous = context.previous.unwrap_or(SENTENCE_START);
        let Some(&context_total) = self.context_totals.get(previous) else {
            return base_log_prob;
        };
        if context_total == 0 {
            return base_log_prob;
        }
        let pair = f64::from(self.raw_pair(context.previous, word));
        let unigram =
            f64::from(self.word_counts.get(word).copied().unwrap_or(0)) / self.total as f64;
        let lambda = interpolation.lambda;
        let bigram = lambda * pair / f64::from(context_total) + (1.0 - lambda) * unigram;
        let personal = match context
            .previous
            .and_then(|p| self.triple_row(context.earlier, p))
        {
            Some((next, triple_total)) if triple_total > 0 => {
                let triple_total = f64::from(triple_total);
                let seen = next.get(word).copied().unwrap_or(0);
                let discount = interpolation.trigram_discount * self.scale();
                let discounted = (f64::from(seen) - discount).max(0.0) / triple_total;
                // 带日期的有效计数可能已经小于绝对折扣；回退只能分到实际扣掉的质量。
                let backoff_mass = if self.count_scale > 1 {
                    next.values()
                        .map(|&units| f64::from(units).min(discount))
                        .sum()
                } else {
                    discount * next.len() as f64
                };
                let backoff = backoff_mass / triple_total;
                discounted + backoff * bigram
            }
            _ => bigram,
        };
        let effective_total = f64::from(context_total) / self.scale();
        let confidence = (effective_total / (effective_total + interpolation.confidence_k))
            .min(interpolation.max_confidence);
        let blended = (1.0 - confidence) * base_log_prob.exp() + confidence * personal;
        blended.max(f64::MIN_POSITIVE).ln()
    }

    /// 上文 (earlier, previous) 下的后词表与总次数；没见过这对上文返回 `None`。
    fn triple_row(
        &self,
        earlier: Option<&str>,
        previous: &str,
    ) -> Option<(&HashMap<String, u32>, u32)> {
        let earlier = earlier.unwrap_or(SENTENCE_START);
        let next = self.triples.get(earlier)?.get(previous)?;
        let total = self.triple_totals.get(earlier)?.get(previous).copied()?;
        Some((next, total))
    }

    /// 所有计数减半，去掉减到零的。
    fn decay(&mut self) {
        let mut pairs: HashMap<String, HashMap<String, u32>> = HashMap::new();
        for (previous, next) in &self.pairs {
            let halved = halve(next);
            if !halved.is_empty() {
                pairs.insert(previous.clone(), halved);
            }
        }
        let mut triples: HashMap<String, HashMap<String, HashMap<String, u32>>> = HashMap::new();
        for (earlier, by_previous) in &self.triples {
            for (previous, next) in by_previous {
                let halved = halve(next);
                if !halved.is_empty() {
                    triples
                        .entry(earlier.clone())
                        .or_default()
                        .insert(previous.clone(), halved);
                }
            }
        }
        *self = Self::from_counts(pairs, triples);
    }

    fn from_counts(
        pairs: HashMap<String, HashMap<String, u32>>,
        triples: HashMap<String, HashMap<String, HashMap<String, u32>>>,
    ) -> Self {
        let mut model = Self {
            pairs,
            triples,
            ..Self::default()
        };
        for (previous, next) in &model.pairs {
            for (word, count) in next {
                *model.context_totals.entry(previous.clone()).or_default() += count;
                *model.word_counts.entry(word.clone()).or_default() += count;
                model.total += u64::from(*count);
            }
        }
        for (earlier, by_previous) in &model.triples {
            let totals = model.triple_totals.entry(earlier.clone()).or_default();
            for (previous, next) in by_previous {
                *totals.entry(previous.clone()).or_default() += next.values().sum::<u32>();
            }
        }
        model
    }

    /// 从 TSV 解析；空行与 `#` 开头的行跳过，三列是二元、四列是三元，格式不对的行返回行号。
    pub fn parse(source: &str) -> Result<Self, usize> {
        let (model, skipped) = Self::parse_lenient(source);
        match skipped.first() {
            Some(&line) => Err(line),
            None => Ok(model),
        }
    }

    /// 同 [`Self::parse`]，但坏行跳过而不是整份报错，返回 (模型, 跳过的行号)。
    /// 学习数据文件可能被崩溃写坏一两行，不能因此丢掉整个个人模型。
    pub fn parse_lenient(source: &str) -> (Self, Vec<usize>) {
        let mut pairs: HashMap<String, HashMap<String, u32>> = HashMap::new();
        let mut triples: HashMap<String, HashMap<String, HashMap<String, u32>>> = HashMap::new();
        let mut skipped = Vec::new();
        for (index, raw) in source.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let fields: Vec<&str> = line.split('\t').collect();
            let (context, word, count) = match fields.as_slice() {
                [previous, word, count] => (vec![*previous], *word, *count),
                [earlier, previous, word, count] => (vec![*earlier, *previous], *word, *count),
                _ => {
                    skipped.push(index + 1);
                    continue;
                }
            };
            let Ok(count) = count.trim().parse::<u32>() else {
                skipped.push(index + 1);
                continue;
            };
            if count == 0 || word.is_empty() {
                continue;
            }
            let slot = match context.as_slice() {
                [previous] => pairs.entry((*previous).to_owned()).or_default(),
                [earlier, previous] => triples
                    .entry((*earlier).to_owned())
                    .or_default()
                    .entry((*previous).to_owned())
                    .or_default(),
                _ => unreachable!(),
            };
            *slot.entry(word.to_owned()).or_default() += count;
        }
        (Self::from_counts(pairs, triples), skipped)
    }

    /// 序列化成 TSV 行（不含表头），二元在前三元在后，各自排好序，便于人看和 diff。
    pub fn to_tsv(&self) -> String {
        let mut rows: Vec<(&str, &str, u32)> = self
            .pairs
            .iter()
            .flat_map(|(previous, next)| {
                next.iter().map(move |(word, count)| {
                    (previous.as_str(), word.as_str(), self.public_count(*count))
                })
            })
            .collect();
        rows.sort_unstable();
        let mut out = String::new();
        for (previous, word, count) in rows {
            if count == 0 {
                continue;
            }
            out.push_str(previous);
            out.push('\t');
            out.push_str(word);
            out.push('\t');
            out.push_str(&count.to_string());
            out.push('\n');
        }
        let mut rows: Vec<(&str, &str, &str, u32)> = self
            .triples
            .iter()
            .flat_map(|(earlier, by_previous)| {
                by_previous.iter().flat_map(move |(previous, next)| {
                    next.iter().map(move |(word, count)| {
                        (
                            earlier.as_str(),
                            previous.as_str(),
                            word.as_str(),
                            self.public_count(*count),
                        )
                    })
                })
            })
            .collect();
        rows.sort_unstable();
        for (earlier, previous, word, count) in rows {
            if count == 0 {
                continue;
            }
            out.push_str(earlier);
            out.push('\t');
            out.push_str(previous);
            out.push('\t');
            out.push_str(word);
            out.push('\t');
            out.push_str(&count.to_string());
            out.push('\n');
        }
        out
    }
}

fn replace_units(table: &mut HashMap<String, u32>, key: &str, value: u32) -> u32 {
    if value == 0 {
        table.remove(key).unwrap_or(0)
    } else {
        table.insert(key.to_owned(), value).unwrap_or(0)
    }
}

fn adjust_units(table: &mut HashMap<String, u32>, key: &str, old: u32, new: u32) {
    let value = table
        .get(key)
        .copied()
        .unwrap_or(0)
        .saturating_sub(old)
        .saturating_add(new);
    replace_units(table, key, value);
}

/// 计数表里某一项减 `by`，减到零就删掉。
fn decrement(table: &mut HashMap<String, u32>, key: &str, by: u32) {
    if let Some(count) = table.get_mut(key) {
        *count = count.saturating_sub(by);
        if *count == 0 {
            table.remove(key);
        }
    }
}

/// 从后词表里退回 `word` 最多 `times` 份，返回实际退回的份数；减到零就删掉。
fn remove_times(next: &mut HashMap<String, u32>, word: &str, times: u32) -> u32 {
    let Some(count) = next.get_mut(word) else {
        return 0;
    };
    let removed = times.min(*count);
    *count -= removed;
    if *count == 0 {
        next.remove(word);
    }
    removed
}

/// 计数减半，去掉减到零的。
fn halve(next: &HashMap<String, u32>) -> HashMap<String, u32> {
    next.iter()
        .filter(|(_, count)| **count >= 2)
        .map(|(word, count)| (word.clone(), count / 2))
        .collect()
}

#[cfg(test)]
mod tests;
