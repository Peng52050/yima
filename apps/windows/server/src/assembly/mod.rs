//! 装配 Engine：Server 里唯一知道具体 Translator / Learner 类型的地方，装的东西与 macOS 的 `host::init` 一致。

mod language_model;
mod spec;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use yima_core::{EmojiTable, Engine, Language};
use yima_dictionary::{Dictionary, WordList};
use yima_learning::{FrequencyLearner, InputLog, PanelUsage, UsageStats, VocabularyBook};
use yima_lm::{TrigramModel, ZHANGJU_FULL_FILE, ZHANGJU_LITE_FILE};
use yima_platform::code_tables::AuxCodeSources;
use yima_platform::pronunciations::load_english_pronunciations;
use yima_platform::{Config, UserDirs, extra_dictionaries};
use yima_translate::{Glossary, LayeredTranslator, PersonalGlossary, downloaded_glossary};

use crate::error::ServerError;

pub use self::language_model::LanguageModelFiles;
pub use self::spec::AssemblySpec;

/// 旧版随知意下载的外部三元模型目录名：随包已内置含章·章句三元模型，启动时清理残留。
const LEGACY_ZHIYI_NGRAM_DIR: &str = "zhiyi-ngram";

pub fn assemble(spec: &AssemblySpec) -> Result<Engine, ServerError> {
    let started = Instant::now();
    let dict_path = yima_format::upgrade_legacy_auto(&spec.dict);
    let dictionary = if spec.require_binary_dictionary {
        Dictionary::open_qj(&dict_path)?
    } else {
        Dictionary::from_path(&dict_path)?
    };
    let learner = match &spec.user {
        Some(user) => load_learner(&user.learning()),
        None => FrequencyLearner::default(),
    };
    tracing::info!(
        entries = dictionary.len(),
        learned = learner.len(),
        dictionary_ms = started.elapsed().as_millis(),
        "dictionary and learning data loaded"
    );
    let mut engine = Engine::new(dictionary).with_learner(Box::new(learner));
    if let Some((language, path)) = &spec.glossary {
        let upgraded = yima_format::upgrade_legacy_auto(path);
        engine = engine.with_translator(Box::new(load_glossary(
            *language,
            &upgraded,
            spec.user.as_ref().map(UserDirs::learning).as_deref(),
        )?));
    }
    if let Some(user) = &spec.user {
        let records = user.records();
        engine = engine
            .with_usage_meter(Box::new(UsageStats::open(&records)))
            .with_panel_history(Box::new(PanelUsage::open(&records)))
            .with_vocabulary_tracker(Box::new(VocabularyBook::open(
                records.join("user-vocab.tsv"),
            )))
            .with_sequence_file(records.join("sequence.tsv"))
            .with_semicolon_phrases_dir(&user.root().join("schemes"), "pinyin")
            .with_symbols_dir(&user.root().join("schemes"))
            .with_tips_dir(&user.root().join("schemes"));
        engine.with_user_words_yaml(user.learning());
        if spec.input_log {
            let path = user.input_log();
            tracing::info!(path = %path.display(), "input log enabled");
            engine = engine.with_input_logger(Box::new(InputLog::open(path)));
        }
    }
    let user_dicts = spec.user.as_ref().map(UserDirs::extra_dict_dirs);
    let user_dicts: Vec<&Path> = user_dicts.iter().flatten().map(PathBuf::as_path).collect();
    engine.set_extra_dictionaries(extra_dictionaries::load(
        spec.bundled_dicts_dir.as_deref(),
        &user_dicts,
        &spec.dictionaries,
    ));
    engine.set_blocked_words(spec.dictionaries.blocked.clone());
    engine.set_base_words(spec.dictionaries.base);
    let aux_sources = AuxCodeSources {
        bundled_codes: spec.bundled_codes_dir.clone(),
        user_codes: spec.user.as_ref().map(UserDirs::code_tables),
        bundled_schemes: spec.bundled_schemes_dir.clone(),
        user_dir: spec.user.as_ref().map(UserDirs::custom),
        schemes_dir: None,
    };
    engine.set_aux_codes(aux_sources.load(&spec.aux_code));
    if let Some(glossary) = spec
        .english_glossary
        .as_deref()
        .map(yima_format::upgrade_legacy_auto)
        .as_deref()
        .and_then(load_english_glossary)
    {
        engine = engine.with_english_translator(Box::new(glossary));
    }
    if let Some(path) = &spec.english {
        let upgraded = yima_format::upgrade_legacy_auto(path);
        let words = WordList::from_path(&upgraded)?;
        tracing::info!(words = words.len(), "english word list loaded");
        engine = engine.with_english(words);
    }
    if let Some(path) = &spec.english_ipa {
        let upgraded = yima_format::upgrade_legacy_auto(path);
        engine.set_english_pronunciations(load_english_pronunciations(&upgraded));
    }
    if let Some(table) = load_emoji(&spec.emoji) {
        tracing::info!(words = table.len(), "emoji table loaded");
        engine = engine.with_emoji(table);
    }
    let (oct_dir, static_lm) = configured_model_settings(spec);
    let user_models = spec.user.as_ref().map(UserDirs::models);
    install_language_models(
        &mut engine,
        spec.language_model.as_ref(),
        &static_lm,
        oct_dir.as_deref(),
        user_models.as_deref(),
    );
    Ok(engine)
}

/// 组装并安装静态三元模型与万象 `.gram` 模型，供启动和热重载共用。
pub(crate) fn install_language_models(
    engine: &mut Engine,
    files: Option<&LanguageModelFiles>,
    static_lm: &str,
    octagram_dir: Option<&Path>,
    user_models_dir: Option<&Path>,
) {
    let octagram = octagram_dir.and_then(|dir| match yima_lm::OctagramModel::open_dir(dir) {
        Ok(Some(model)) if model.can_score_runtime() => {
            tracing::info!(
                path = %model.path().display(),
                format = model.format(),
                "octagram .gram language model loaded"
            );
            Some(Arc::new(model))
        }
        Ok(Some(model)) => {
            tracing::warn!(
                format = model.format(),
                "Octagram scoring is unverified; keeping the existing model"
            );
            None
        }
        Ok(None) => None,
        Err(error) => {
            tracing::warn!(%error, dir = %dir.display(), "octagram .gram load failed");
            None
        }
    });
    if let Some(files) = files
        && let Some(model) = load_static_language_model(files, static_lm)
    {
        engine.set_phrase_model(Some(Arc::clone(&model) as _));
        if let Some(oct) = octagram {
            engine.set_language_model(Box::new(yima_lm::CompositeLanguageModel::new(oct, model)));
        } else {
            engine.set_language_model(Box::new(model));
        }
        if let Some(models) = user_models_dir {
            cleanup_legacy_zhiyi_ngram(models);
        }
    } else {
        engine.set_phrase_model(None);
        if let Some(oct) = octagram {
            engine.set_language_model(Box::new(oct));
        } else {
            engine.set_language_model(Box::new(yima_core::sentence::NoLanguageModel));
        }
    }
}

/// 按配置或默认 `user/models` 目录解析 `.gram` 所在目录。
pub(crate) fn resolve_octagram_dir(configured: &str, user_models: Option<&Path>) -> Option<PathBuf> {
    let raw = configured.trim();
    if !raw.is_empty() {
        return Some(PathBuf::from(raw));
    }
    user_models.filter(|p| p.is_dir()).map(Path::to_path_buf)
}

/// 从用户目录一次性读取 `[model] octagram_dir` 与 `static_lm`（避免启动时重复解析 `config.toml`）。
fn configured_model_settings(spec: &AssemblySpec) -> (Option<PathBuf>, String) {
    let Some(user) = &spec.user else {
        return (None, "auto".to_owned());
    };
    let config_path = user.root().join("config.toml");
    if config_path.is_file() {
        match Config::load(&config_path) {
            Ok(config) => {
                return (
                    resolve_octagram_dir(&config.model.octagram_dir, Some(&user.models())),
                    config.model.normalized_static_lm().to_owned(),
                );
            }
            Err(error) => {
                tracing::warn!(%error, path = %config_path.display(), "读取 [model] 配置失败，按默认处理");
            }
        }
    }
    (
        resolve_octagram_dir("", Some(&user.models())),
        "auto".to_owned(),
    )
}

/// 按 `static_lm` 策略加载静态三元语言模型，支持 `full -> lite -> none` 优雅降级。
pub(crate) fn load_static_language_model(
    files: &LanguageModelFiles,
    static_lm: &str,
) -> Option<Arc<TrigramModel>> {
    let mode = match static_lm.trim().to_ascii_lowercase().as_str() {
        "full" => "full",
        "lite" => "lite",
        "off" => "off",
        _ => "auto",
    };
    if mode == "off" {
        tracing::info!("静态三元语言模型已关闭（static_lm = \"off\"），使用纯词库模式");
        return None;
    }
    // 每种体积分别试新版容器、旧版容器，不让仅通过通用文件头校验的坏模型挡住旧版。
    // lite 是显式偏好，不能从轻量版偷偷升级为完整版。
    let mut candidates = Vec::new();
    if let Some(dir) = files.path().parent() {
        let base_names: &[&str] = if mode == "lite" {
            &[ZHANGJU_LITE_FILE]
        } else {
            &[ZHANGJU_FULL_FILE, ZHANGJU_LITE_FILE]
        };
        for name in base_names {
            let old = dir.join(name);
            candidates.extend(
                [old.with_extension("ymm"), old]
                    .into_iter()
                    .filter(|p| p.is_file()),
            );
        }
    }

    if candidates.is_empty() {
        tracing::warn!(
            mode,
            "未找到可用的静态三元语言模型文件，降级为纯词库模式启动"
        );
        return None;
    }

    for (idx, path) in candidates.iter().enumerate() {
        let started = Instant::now();
        match TrigramModel::open(path) {
            Ok(model) => {
                let model = Arc::new(model);
                let meta = model.metadata();
                tracing::info!(
                    mode,
                    path = %path.display(),
                    name = meta.map_or("raw", |m| m.name.as_str()),
                    version = meta.map_or("raw", |m| m.version.as_str()),
                    load_ms = started.elapsed().as_millis(),
                    "trigram language model loaded"
                );
                return Some(model);
            }
            Err(error) => {
                let has_fallback = idx + 1 < candidates.len();
                if has_fallback {
                    tracing::warn!(
                        %error,
                        mode,
                        path = %path.display(),
                        "static trigram model failed; trying next compatible file"
                    );
                } else {
                    tracing::warn!(
                        %error,
                        mode,
                        path = %path.display(),
                        "静态三元语言模型加载失败，降级为纯词库模式启动"
                    );
                }
            }
        }
    }
    None
}

/// 随包已切换为含章·章句三元模型，清理旧版本遗留在 `downloads\models\zhiyi-ngram\` 下的外部 `zh.ngram` 及缓存。
fn cleanup_legacy_zhiyi_ngram(models: &Path) {
    let dir = models.join(LEGACY_ZHIYI_NGRAM_DIR);
    if !dir.exists() {
        return;
    }
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => tracing::info!(path = %dir.display(), "removed legacy zhiyi-ngram directory"),
        Err(error) => {
            tracing::warn!(path = %dir.display(), %error, "failed to remove legacy zhiyi-ngram directory");
        }
    }
}

/// 读不了就退回只在内存里学，不拿空表覆盖用户文件。
fn load_learner(dir: &Path) -> FrequencyLearner {
    let path = dir.join("user.tsv");
    match FrequencyLearner::from_path(&path) {
        Ok(learner) => learner,
        Err(error) => {
            tracing::error!(path = %path.display(), %error, "学习数据读取失败，本次只在内存里学习");
            FrequencyLearner::default()
        }
    }
}

/// 配置里的学习语言；`off` 为 `None`（不显示译文），写得不认识按英文。
pub fn learning_language(config: &Config) -> Option<Language> {
    if config.general.learning_language_off() {
        return None;
    }
    let code = &config.general.learning_language;
    Some(code.parse().unwrap_or_else(|_| {
        tracing::warn!(code, "不认识的学习语言，按英文");
        Language::English
    }))
}

/// 某语言的释义表：设置页下载的（`downloads\glossaries\`，`downloads` 是下载目录）优先，其次 `<root>/data/generated/` 打包过的 `.qj`，
/// 再次同一目录里开发时导出的 TSV；都没有为 `None`。
///
/// 启动装配（main）与热加载（swap_translator）都走这里。中文那张是英→中表，缺失本就可选、保持静默；
/// 其他学习语言几处都缺时警告一条——只陈述查找事实，不断言后果，
/// 因为两种语境后果不同：启动装配时是候选旁不显示译文；热加载时旧译文继续显示（由
/// reload/mod.rs 那条「没有这门语言的释义表，学习语言不变」说明）。
pub fn glossary_file(root: &Path, downloads: Option<&Path>, language: Language) -> Option<PathBuf> {
    let code = language.code();
    let candidates = [
        downloads.map(|dir| downloaded_glossary(dir, language)),
        yima_platform::resources::find_compatible_file(
            &root
                .join("data/generated")
                .join(format!("glossary-{code}.qj")),
        ),
        Some(
            root.join("data/generated")
                .join(format!("glossary-{code}.tsv")),
        ),
    ];
    if let Some(path) = candidates.iter().flatten().find(|path| path.is_file()) {
        return Some(path.clone());
    }
    if language != Language::Chinese {
        tracing::warn!(
            language = code,
            bundled = %root.join("data/generated").display(),
            "no glossary found for the learning language"
        );
    }
    None
}

/// 英→中释义表（英文候选右侧的中文）：装不上记日志返回 `None`。启动装配与下载后重装共用。
pub fn load_english_glossary(path: &Path) -> Option<Glossary> {
    match Glossary::from_path(Language::Chinese, path) {
        Ok(glossary) => {
            tracing::info!(glosses = glossary.len(), "英→中释义表已加载");
            Some(glossary)
        }
        Err(error) => {
            tracing::warn!(%error, "英→中释义表加载失败");
            None
        }
    }
}

/// 随包释义表叠上学习数据目录里的个人释义表（`user-glossary-<语言>.tsv`）。启动装配与热加载换语言共用。
pub(crate) fn load_glossary(
    language: Language,
    path: &Path,
    learning: Option<&Path>,
) -> Result<LayeredTranslator, ServerError> {
    let bundled = Glossary::from_path(language, path)?;
    let personal = match learning {
        Some(dir) => PersonalGlossary::open(
            language,
            dir.join(format!("user-glossary-{}.tsv", language.code())),
        ),
        None => PersonalGlossary::in_memory(language),
    };
    if !personal.is_empty() {
        tracing::info!(
            language = language.code(),
            entries = personal.len(),
            "个人释义表已加载"
        );
    }
    Ok(LayeredTranslator::new(bundled, personal))
}

/// 几张 emoji 表合成一张；坏的跳过。
fn load_emoji(paths: &[std::path::PathBuf]) -> Option<EmojiTable> {
    let mut merged: Option<EmojiTable> = None;
    for path in paths {
        match EmojiTable::from_path(path) {
            Ok(table) => match &mut merged {
                Some(all) => all.merge(table),
                None => merged = Some(table),
            },
            Err(error) => tracing::warn!(%error, path = %path.display(), "emoji 表加载失败，跳过"),
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_legacy_zhiyi_ngram_removes_stale_directory() {
        let root =
            std::env::temp_dir().join(format!("yima-legacy-zhiyi-ngram-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let legacy = root.join(LEGACY_ZHIYI_NGRAM_DIR);
        std::fs::create_dir_all(&legacy).unwrap();
        std::fs::write(legacy.join("zh.ngram"), b"stale").unwrap();
        std::fs::write(legacy.join("zh.words.qj"), b"cache").unwrap();

        cleanup_legacy_zhiyi_ngram(&root);
        assert!(!legacy.exists());
        // 不存在时再次调用安全返回
        cleanup_legacy_zhiyi_ngram(&root);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn minimal_ngram_bytes(word: &str) -> Vec<u8> {
        let mut sorted = vec!["<unk>", word];
        sorted.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
        let q = |v: f64| (v * 2048.0).round() as i16;
        let mut offsets = vec![0u32];
        let mut offset = 0u32;
        for w in &sorted {
            offset += w.len() as u32;
            offsets.push(offset);
        }
        let n1 = sorted.len() as u32;
        let mut out = Vec::new();
        let align = |buf: &mut Vec<u8>| buf.resize(buf.len().div_ceil(8) * 8, 0);
        out.extend_from_slice(b"ZYNGRAM1");
        for n in [n1, 0, 0, 0] {
            out.extend_from_slice(&n.to_le_bytes());
        }
        let sections: Vec<Vec<u8>> = vec![
            offsets.iter().flat_map(|v| v.to_le_bytes()).collect(),
            sorted.iter().flat_map(|w| w.as_bytes().to_vec()).collect(),
            sorted.iter().flat_map(|_| q(-2.0).to_le_bytes()).collect(),
            sorted.iter().flat_map(|_| q(0.0).to_le_bytes()).collect(),
            vec![0u32; (n1 as usize) + 1]
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            0u32.to_le_bytes().to_vec(),
            Vec::new(),
            Vec::new(),
        ];
        for section in sections {
            align(&mut out);
            out.extend_from_slice(&section);
        }
        out
    }

    #[test]
    fn static_lm_modes_and_graceful_fallback() {
        use yima_core::sentence::LanguageModel;

        let root =
            std::env::temp_dir().join(format!("yima-static-lm-fallback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        let full = root.join(ZHANGJU_FULL_FILE);
        let lite = root.join(ZHANGJU_LITE_FILE);
        std::fs::write(&full, minimal_ngram_bytes("完整")).unwrap();
        std::fs::write(&lite, minimal_ngram_bytes("轻量")).unwrap();
        let files = LanguageModelFiles::find(&root).unwrap();

        // off 模式不加载任何模型
        assert!(load_static_language_model(&files, "off").is_none());

        // lite 模式优先选 lite
        {
            let lite_model = load_static_language_model(&files, "lite").expect("lite loads");
            assert!(lite_model.log_prob(None, "轻量").is_some());
            assert!(lite_model.log_prob(None, "完整").is_none());
        }

        // full 损坏时优雅回退到 lite
        std::fs::write(&full, b"corrupt-qjm").unwrap();
        {
            let fallback = load_static_language_model(&files, "full").expect("fallback to lite");
            assert!(fallback.log_prob(None, "轻量").is_some());

            let auto_fallback =
                load_static_language_model(&files, "auto").expect("auto fallback to lite");
            assert!(auto_fallback.log_prob(None, "轻量").is_some());
        }

        // full 与 lite 同时损坏时降级为 None（纯词库模式）；Windows mmap 释放后再覆写文件
        std::fs::write(&lite, b"corrupt-lite").unwrap();
        assert!(load_static_language_model(&files, "auto").is_none());
        assert!(load_static_language_model(&files, "full").is_none());

        let _ = std::fs::remove_dir_all(&root);
    }
    #[test]
    fn static_lm_tries_new_and_legacy_for_each_size_before_changing_size() {
        use yima_core::sentence::LanguageModel;

        let root =
            std::env::temp_dir().join(format!("yima-static-lm-migration-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let full = root.join(ZHANGJU_FULL_FILE);
        let preferred = full.with_extension("ymm");
        let light = root.join(ZHANGJU_LITE_FILE).with_extension("ymm");
        std::fs::write(&preferred, minimal_ngram_bytes("新版")).unwrap();
        std::fs::write(&full, minimal_ngram_bytes("旧版")).unwrap();
        std::fs::write(&light, minimal_ngram_bytes("轻版")).unwrap();
        let files = LanguageModelFiles::find(&root).unwrap();
        assert!(
            load_static_language_model(&files, "full")
                .unwrap()
                .log_prob(None, "新版")
                .is_some()
        );
        assert!(
            load_static_language_model(&files, "lite")
                .unwrap()
                .log_prob(None, "轻版")
                .is_some()
        );
        std::fs::write(&preferred, b"invalid").unwrap();
        assert!(
            load_static_language_model(&files, "auto")
                .unwrap()
                .log_prob(None, "旧版")
                .is_some()
        );
        std::fs::write(&full, b"invalid").unwrap();
        assert!(
            load_static_language_model(&files, "full")
                .unwrap()
                .log_prob(None, "轻版")
                .is_some()
        );
        std::fs::remove_file(light).unwrap();
        assert!(load_static_language_model(&files, "lite").is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
