//! 在有限预算内查找形码键串的两种不同切分，独立于同码重词计数。

use std::collections::{BTreeSet, HashSet, VecDeque};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeBoundaries {
    /// 仅验证了给定的静态编码集合，并不声明键盘状态机或实际组合词可达。
    Unique,

    Ambiguous {
        keys: String,
        left: Vec<String>,
        right: Vec<String>,
    },

    /// 表规模或残串搜索超预算，不能标成通过。
    Unverified,
}

const MAX_CODES: usize = 65_536;
const MAX_CODE_LEN: usize = 32;
const MAX_STATES: usize = 4096;
const MAX_STEPS: usize = 200_000;
const MAX_WITNESS_WORDS: usize = 64;

struct Residual<'a> {
    rest: &'a str,
    // true 表示左边更长，下一步给右边追加完整码。
    left_longer: bool,
    left: Vec<&'a str>,
    right: Vec<&'a str>,
}

fn enqueue<'a>(
    queue: &mut VecDeque<Residual<'a>>,
    seen: &mut HashSet<(&'a str, bool)>,
    state: Residual<'a>,
) -> bool {
    let key = (state.rest, state.left_longer);
    if seen.contains(&key) {
        return true;
    }
    if seen.len() >= MAX_STATES || state.left.len() + state.right.len() > MAX_WITNESS_WORDS {
        return false;
    }
    seen.insert(key);
    queue.push_back(state);
    true
}

/// 对重码去重，Sardinas–Patterson 残串有限图上的 BFS 同时保留两个路径。
pub fn check_code_boundaries<'a>(codes: impl IntoIterator<Item = &'a str>) -> CodeBoundaries {
    let mut set = BTreeSet::new();
    for code in codes {
        if code.is_empty() || !code.is_ascii() || code.len() > MAX_CODE_LEN {
            return CodeBoundaries::Unverified;
        }
        set.insert(code);
        if set.len() > MAX_CODES {
            return CodeBoundaries::Unverified;
        }
    }
    let mut queue = VecDeque::new();
    let mut seen = HashSet::new();
    let mut work = 0;
    let mut incomplete = false;
    for &word in &set {
        for end in 1..word.len() {
            work += 1;
            if work > MAX_STEPS {
                return CodeBoundaries::Unverified;
            }
            let prefix = &word[..end];
            if set.contains(prefix) {
                incomplete |= !enqueue(
                    &mut queue,
                    &mut seen,
                    Residual {
                        rest: &word[end..],
                        left_longer: true,
                        left: vec![word],
                        right: vec![prefix],
                    },
                );
            }
        }
    }
    while let Some(state) = queue.pop_front() {
        let rest = state.rest;
        let shorter = (1..rest.len())
            .map(|end| &rest[..end])
            .filter(|prefix| set.contains(prefix));
        let longer = set
            .range(rest..)
            .copied()
            .take_while(|word| word.starts_with(rest));
        for word in shorter.chain(longer) {
            work += 1;
            if work > MAX_STEPS {
                return CodeBoundaries::Unverified;
            }
            let mut left = state.left.clone();
            let mut right = state.right.clone();
            if state.left_longer {
                right.push(word);
            } else {
                left.push(word);
            }
            if word == rest {
                return CodeBoundaries::Ambiguous {
                    keys: left.concat(),
                    left: left.into_iter().map(str::to_owned).collect(),
                    right: right.into_iter().map(str::to_owned).collect(),
                };
            }
            let (rest, left_longer) = if let Some(suffix) = rest.strip_prefix(word) {
                (suffix, state.left_longer)
            } else {
                (&word[rest.len()..], !state.left_longer)
            };
            incomplete |= !enqueue(
                &mut queue,
                &mut seen,
                Residual {
                    rest,
                    left_longer,
                    left,
                    right,
                },
            );
        }
    }
    if incomplete {
        CodeBoundaries::Unverified
    } else {
        CodeBoundaries::Unique
    }
}

#[cfg(test)]
mod tests {
    use super::{CodeBoundaries, check_code_boundaries};

    #[test]
    fn finds_witness_after_deduplicating_equal_codes() {
        let pairs = ["AAB", "AABA", "AB", "AAB"];
        let CodeBoundaries::Ambiguous { keys, left, right } = check_code_boundaries(pairs) else {
            panic!("残串搜索应找到不同切分");
        };
        assert_eq!(keys, "AABAAB");
        assert_ne!(left, right);
        assert_eq!(left.concat(), keys);
        assert_eq!(right.concat(), keys);
        assert!([left, right].contains(&vec!["AAB".into(), "AAB".into()]));
    }

    #[test]
    fn detects_unique_and_unverified_tables() {
        // AU, AUB, AUBB：U 展开后仍可唯一切分。
        assert_eq!(
            check_code_boundaries(["AA", "AB", "AAB", "ABB", "AABB", "ABBB"]),
            CodeBoundaries::Unique
        );
        assert_eq!(check_code_boundaries(["💡"]), CodeBoundaries::Unverified);
    }
}
