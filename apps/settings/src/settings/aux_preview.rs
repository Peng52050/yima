//! 设置内存里的辅码样例。引擎没有注入学习、日志、云服务或外部窗口。

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use bamboo_slip::{Edit, TextEdit};
use yima_core::{CandidateKind, Engine, ShuangpinLayout};
use yima_dictionary::{AuxCodeLookup, AuxCodeTable, Dictionary};
use yima_platform::{AuxCodeConfig, Config};

const DEMO_DICTIONARY: &str = "利\tli\t100\n力\tli\t90\n立\tli\t80\n你\tni\t100\n拟\tni\t80\n权利\tquan li\t100\n权力\tquan li\t90\n全力\tquan li\t80\n";

const DEMO_CODES: &str = "利\tp\n力\tz\n立\tn\n你\trf\n拟\trn\n权利\tp\n权力\tz\n全力\tz\n";
const MAX_KEYS: usize = 40;

type Loaded = (String, Arc<dyn AuxCodeLookup>);
struct Cache {
    checked: Instant,

    config: AuxCodeConfig,

    stamp: Vec<(PathBuf, Option<SystemTime>, u64)>,

    loaded: Option<Loaded>,
}

#[derive(Default)]
pub struct AuxPreview {
    pub fields: [TextEdit; 2],

    pub ding: [TextEdit; 3],

    cache: RefCell<Option<Cache>>,
}

impl AuxPreview {
    pub(super) fn edit(&mut self, index: usize, edit: &Edit) {
        if let Some(field) = self.fields.get_mut(index) {
            edit_keys(field, edit);
        }
    }

    pub(super) fn edit_ding(&mut self, index: usize, edit: &Edit) {
        if let Some(field) = self.ding.get_mut(index) {
            edit_keys(field, edit);
        }
    }

    pub(super) fn reset_ding(&mut self, index: usize) {
        if let Some(field) = self.ding.get_mut(index) {
            *field = TextEdit::new("");
        }
    }

    pub(super) fn reset(&mut self, index: usize) {
        if let Some(field) = self.fields.get_mut(index) {
            *field = TextEdit::new("");
        }
        let _ = self.cache.get_mut().take();
    }

    pub fn table(&self, config: &AuxCodeConfig) -> Option<Loaded> {
        let mut cache = self.cache.borrow_mut();
        if let Some(previous) = cache.as_ref()
            && previous.config == *config
            && previous.checked.elapsed() < Duration::from_secs(2)
        {
            return previous.loaded.clone();
        }
        let sources = crate::library::preview_aux_sources();
        let stamp = sources.preview_stamp(config);
        if let Some(previous) = cache.as_mut()
            && previous.config == *config
            && previous.stamp == stamp
        {
            previous.checked = Instant::now();
            return previous.loaded.clone();
        }
        let loaded = sources.load_for_preview(config);
        *cache = Some(Cache {
            checked: Instant::now(),
            config: config.clone(),
            stamp,
            loaded: loaded.clone(),
        });
        loaded
    }
}

fn edit_keys(field: &mut TextEdit, edit: &Edit) {
    // 此页面不执行文本框的复制／剪切回执；复制按键由专门按钮处理。
    let _ = field.apply(edit);
    if field.text().len() > MAX_KEYS {
        let end = field
            .text()
            .char_indices()
            .map(|(i, _)| i)
            .take_while(|&i| i <= MAX_KEYS)
            .last()
            .unwrap_or(0);
        *field = TextEdit::new(&field.text()[..end]);
    }
}

pub struct Trial {
    pub before: Vec<String>,

    pub after: Vec<String>,

    pub sample: String,

    pub matched_tail: String,

    pub missing_example_code: bool,

    pub ignored_key: bool,

    pub direct: bool,

    pub active: bool,

    pub gather_example: Option<String>,
}

pub fn run_trial(
    config: &Config,
    custom_layout: Option<Arc<ShuangpinLayout>>,
    table: Option<Arc<dyn AuxCodeLookup>>,
    phrase: bool,
    typed: &str,
) -> Trial {
    let dictionary = Dictionary::parse(DEMO_DICTIONARY).expect("valid preview dictionary");
    let demo = table.is_none();
    let table = table
        .unwrap_or_else(|| Arc::new(AuxCodeTable::parse(DEMO_CODES).expect("valid preview codes")));

    let general = &config.general;
    let mut engine = Engine::new(dictionary);
    let layout =
        custom_layout.or_else(|| general.shuangpin().map(|sp| Arc::new(sp.layout().clone())));
    engine.set_shuangpin_layout(layout.clone());
    engine.set_fuzzy(config.fuzzy.clone());
    engine.set_private(true);
    engine.set_aux_mode(general.aux_code_mode());
    engine.set_aux_code_key(general.aux_code_key(), general.page_keys());
    engine.set_aux_gather_key(general.aux_code_gather_key(), general.page_keys());
    engine.set_aux_alphabet(&config.aux_code.alphabet);
    engine.set_aux_enabled(config.aux_code.enabled || demo);
    engine.set_aux_codes(vec![table.clone()]);

    let encode = |syllable: &str| {
        layout.as_ref().map_or_else(
            || Some(syllable.to_owned()),
            |layout| layout.encode(syllable).map(|pair| pair.iter().collect()),
        )
    };
    let base = if phrase {
        encode("quan").zip(encode("li")).map(|(a, b)| a + &b)
    } else {
        encode("li")
    }
    .unwrap_or_default();
    let direct = engine.direct_aux_active();
    let active = config.aux_code.enabled || demo;
    let prefix = table
        .codes_of("利")
        .into_iter()
        .filter_map(|code| code.chars().next())
        .find(|c| {
            if config.aux_code.alphabet.trim().is_empty() {
                c.is_ascii_lowercase() || table.has_extra_key(*c)
            } else {
                config.aux_code.alphabet.contains(*c)
            }
        });
    let mut sample = base.clone();
    if let Some(c) = prefix.filter(|_| !base.is_empty() && active) {
        if !direct {
            sample.push(engine.aux_code_key());
        }
        sample.push(c);
    }
    let gather_example = if direct {
        engine.aux_gather_key().and_then(|gather_key| {
            encode("ni").and_then(|keys| {
                table.codes_of("你").into_iter().find_map(|code| {
                    (code.len() == 2 && code.chars().all(|c| c.is_ascii_lowercase()))
                        .then(|| format!("{keys}{code}{gather_key}"))
                })
            })
        })
    } else {
        None
    };

    let input = if typed.is_empty() { &sample } else { typed };
    let before_keys: &str = if direct {
        &base
    } else {
        input
            .split_once(engine.aux_code_key())
            .map_or(base.as_str(), |(pinyin, _)| pinyin)
    };
    replay(&mut engine, before_keys);
    let before = candidates(&engine);
    engine.clear_aux();
    engine.clear();
    let ignored_key = replay(&mut engine, input);
    let after = candidates(&engine);
    let matched_tail =
        after
            .iter()
            .filter_map(|word| word.chars().last())
            .fold(String::new(), |mut tails, c| {
                if !tails.contains(c) {
                    tails.push(c);
                }
                tails
            });
    Trial {
        before,
        after,
        sample,
        matched_tail,
        missing_example_code: prefix.is_none(),
        ignored_key,
        direct,
        active,
        gather_example,
    }
}

fn replay(engine: &mut Engine, input: &str) -> bool {
    let mut ignored = false;
    for c in input.chars().take(MAX_KEYS) {
        if engine.aux_trigger(c) {
            engine.enter_aux();
        } else if engine.in_aux() {
            ignored |= !engine.push_aux_code(c);
        } else if c.is_ascii_lowercase()
            || c == '\''
            || (c == ';' && engine.takes_semicolon())
            || engine.takes_aux_gather(c)
        {
            engine.push(c);
        } else {
            ignored = true;
        }
    }
    ignored
}

fn candidates(engine: &Engine) -> Vec<String> {
    engine.query().map_or_else(
        |_| vec![],
        |query| {
            query
                .candidates
                .items
                .into_iter()
                .filter(|c| c.kind == CandidateKind::Chinese)
                .map(|c| c.text)
                .collect()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_uses_actual_trigger_and_exits_on_removed_suffix() {
        let mut config = Config::default();
        config.aux_code.enabled = true;
        config.general.aux_code_key = "=".to_owned();
        let one = run_trial(&config, None, None, false, "li=p");
        assert_eq!(one.sample, "li=p");
        assert!(one.before.len() > one.after.len());
        assert_eq!(one.after, ["利"]);
        assert!(!one.ignored_key);
        let restored = run_trial(&config, None, None, false, "li=");
        assert_eq!(restored.before, restored.after);
        let former = run_trial(&config, None, None, false, "li;p");
        assert!(former.ignored_key);
    }

    #[test]
    fn demo_word_candidates_follow_the_sample_codes() {
        let mut config = Config::default();
        config.aux_code.enabled = true;
        let demo = run_trial(&config, None, None, true, "quanli;z");
        assert!(demo.before.iter().any(|word| word == "权利"));
        assert!(!demo.after.iter().any(|word| word == "权利"));
        assert!(demo.after.iter().any(|word| word == "权力"));
        assert!(demo.after.iter().any(|word| word == "全力"));
    }

    #[test]
    fn direct_mode_falls_back_to_trigger_for_full_pinyin() {
        let mut config = Config::default();
        config.general.aux_code_mode = "direct".into();
        config.general.aux_code_key = "=".into();
        config.aux_code.enabled = true;
        let trial = run_trial(&config, None, None, false, "");
        assert!(!trial.direct);
        assert_eq!(trial.sample, "li=p");
        assert!(trial.gather_example.is_none());
    }

    #[test]
    fn chosen_table_and_custom_direct_gather_key_drive_example() {
        let mut config = Config::default();
        config.general.scheme = "xiaohe".into();
        config.general.aux_code_mode = "direct".into();
        config.general.aux_code_gather_key = "=".into();
        config.aux_code.enabled = true;
        let table = Arc::new(AuxCodeTable::parse("利\tx\n力\tz\n你\trf\n").unwrap());
        let trial = run_trial(&config, None, Some(table), false, "");
        assert!(trial.direct);
        assert_eq!(trial.sample, "lix");
        assert_eq!(trial.gather_example.as_deref(), Some("nirf="));
    }
}
