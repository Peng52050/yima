//! 含 `zh` / `ch` / `sh` 歧义的纯简拼整句：走字节偏移音节 DAG，让双字母声母与拆开的两个单字母声母一起竞争。

use crate::engine::Learner;
use crate::sentence::{self, Conversion};
use crate::{Engine, Segmentation};

/// 纯简拼字节偏移 DAG 里双字母声母边（`zh` / `ch` / `sh`，吃 2 键产 1 音节）的均衡代价：
/// 拆成两个单字母声母（`z + h` / `c + h` / `s + h`）会多出 1 个音节（多 0–1 次 bigram 转移，约 −5 到 −7）；
/// 给双字母声母边扣这个代价后，双声母能凑出高频词（`wbsh` → 我不是）时仍稳居第一，
/// 凑不出时拆成两声母的通顺长句（`wxqsh` → 我想去上海、`jtqsh` → 今天去上海）可以胜出。
const DIGRAPH_INITIAL_PENALTY: f64 = 3.0;

/// Rime `abbrev/^([zcs]h).+$/$1/` 启用后，`zh/ch/sh` 视为整体（`ch'sh` → 城市），拆成单字母声母带轻度惩罚（`c'h's'h`）。
const SPLIT_DIGRAPH_PENALTY: f64 = 1.0;

/// 纯简拼整句走字节偏移 DAG 的最短按键数：3 字母含 `zh/ch/sh`（`csh`、`bzh`、`dsh`）主要在打 2–3 字词，
/// 词级已按上下文分公平竞争，不必用 DAG 拼出「从上海」「年之后」这类整句压过词级首选。
const MIN_ABBR_LATTICE_LETTERS: usize = 4;

impl Engine {
    /// 含 `zh` / `ch` / `sh` 双字母声母歧义的纯简拼/混合简拼（≥ 4 键，如 `wxqsh`、`haosh`）：
    /// 改走字节偏移音节 DAG，让双字母声母与拆成两个单字母声母的所有组合在一次 Viterbi 里竞争。
    pub(in crate::engine) fn is_ambiguous_abbreviated(&self, best: &Segmentation) -> bool {
        self.super_abbreviation
            && self.shuangpin.is_none()
            && !self.zhuyin
            && best.letters() >= MIN_ABBR_LATTICE_LETTERS
            && best.syllables.len() >= 2
            && best.syllables.iter().any(|s| !s.complete)
            && best
                .syllables
                .iter()
                .any(|s| !s.complete && matches!(s.text.as_str(), "zh" | "ch" | "sh"))
    }

    /// 在字节偏移 DAG 上做含 `zh/ch/sh` 歧义的简拼整句转换：每个双字母声母位同时挂
    /// 「跨 2 顶点的双声母边」与「两段跨 1 顶点的单声母边」。
    pub(in crate::engine) fn abbreviated_lattice_paths(
        &self,
        best: &Segmentation,
        want: usize,
    ) -> Vec<Conversion> {
        let digraph_whole = self.super_abbrev.digraph_whole_priority;
        let digraph_penalty = if digraph_whole {
            0.0
        } else {
            DIGRAPH_INITIAL_PENALTY
        };
        let split_penalty = if digraph_whole {
            SPLIT_DIGRAPH_PENALTY
        } else {
            0.0
        };
        // 先算顶点总数：不完整双字母声母占 2 格，其余音节占 1 格
        let total_vertices: usize = best
            .syllables
            .iter()
            .map(|s| {
                if !s.complete && matches!(s.text.as_str(), "zh" | "ch" | "sh") {
                    2
                } else {
                    1
                }
            })
            .sum();
        let mut graph: Vec<Vec<sentence::LatticeEdge<'_>>> =
            (0..total_vertices).map(|_| Vec::new()).collect();
        // 每条边对应的模糊音展开模式单独存，再借给 `LatticeEdge`
        let mut expanded_storage: Vec<(usize, usize, f64, crate::fuzzy::Expanded)> = Vec::new();
        let mut pos = 0;
        for syllable in &best.syllables {
            let text = syllable.text.as_str();
            if !syllable.complete && matches!(text, "zh" | "ch" | "sh") {
                let first = &text[..1];
                let second = &text[1..];
                expanded_storage.push((
                    pos,
                    pos + 2,
                    digraph_penalty,
                    self.fuzzy
                        .expand(&[yima_dictionary::SyllablePattern::prefix(text)]),
                ));
                expanded_storage.push((
                    pos,
                    pos + 1,
                    split_penalty,
                    self.fuzzy
                        .expand(&[yima_dictionary::SyllablePattern::prefix(first)]),
                ));
                expanded_storage.push((
                    pos + 1,
                    pos + 2,
                    split_penalty,
                    self.fuzzy
                        .expand(&[yima_dictionary::SyllablePattern::prefix(second)]),
                ));
                pos += 2;
            } else {
                expanded_storage.push((
                    pos,
                    pos + 1,
                    0.0,
                    self.fuzzy.expand(&[syllable.pattern()]),
                ));
                pos += 1;
            }
        }
        for (from, to, penalty, expanded) in &expanded_storage {
            if let Some(patterns) = expanded.positions().into_iter().next() {
                graph[*from].push(sentence::LatticeEdge {
                    to: *to,
                    patterns,
                    penalty: *penalty,
                    aux: None,
                });
            }
        }
        let dictionaries = self.all_dictionaries();
        let input = sentence::SearchInput::new(
            &dictionaries,
            &*self.language_model,
            self.personal(),
            |text| self.learner.weight(text),
            |_, _| 0.0,
        )
        .with_limits(self.search_limits);
        let beam = self.search_limits.beam_width;
        let mut paths = sentence::convert_lattice_paths(
            &input,
            &graph,
            beam,
            want,
            &mut self.span_cache.borrow_mut(),
        );
        // `DIGRAPH_INITIAL_PENALTY` 是跨音节数长度均衡偏置，不是敲错代价，不把原样简拼路径标成 altered
        for path in &mut paths {
            path.penalty = 0.0;
        }
        paths
    }
}

#[cfg(test)]
mod tests {
    use crate::parser::Syllable;
    use crate::{Engine, Segmentation};
    use yima_dictionary::Dictionary;

    #[test]
    fn super_abbreviation_only_controls_the_extra_lattice() {
        let mut engine = Engine::new(Dictionary::parse("我想\two xiang\t100\n").unwrap());
        let best = Segmentation {
            syllables: ["w", "x", "q", "sh"]
                .into_iter()
                .map(Syllable::partial)
                .collect(),
        };
        assert!(engine.is_ambiguous_abbreviated(&best));
        engine.set_uv_equivalence(false);
        assert!(engine.is_ambiguous_abbreviated(&best));
        engine.set_super_abbreviation(false);
        assert!(!engine.is_ambiguous_abbreviated(&best));
        for key in "wx".chars() {
            engine.push(key);
        }
        assert!(
            engine
                .query()
                .unwrap()
                .candidates
                .items
                .iter()
                .any(|item| item.text == "我想")
        );
    }

    #[test]
    fn rime_digraph_rule_prefers_city_over_split_initials_and_erase_frees_hm() {
        let dict = Dictionary::parse(
            "城市\tcheng shi\t5000\n\
             吃\tchi\t2000\n\
             好\thao\t4000\n\
             睡\tshui\t2000\n\
             好吗\thao ma\t6000\n\
             噷\thm\t9000\n",
        )
        .unwrap();
        let mut engine = Engine::new(dict);
        engine.set_super_abbrev_profile(crate::SuperAbbrevProfile::builtin_default());

        engine.set_input("chsh");
        let chsh: Vec<String> = engine
            .query()
            .unwrap()
            .candidates
            .items
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert_eq!(chsh[0], "城市");

        engine.set_input("hm");
        let hm: Vec<String> = engine
            .query()
            .unwrap()
            .candidates
            .items
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert_eq!(hm[0], "好吗");
        assert!(!hm.iter().any(|w| w == "噷"));
    }
}
