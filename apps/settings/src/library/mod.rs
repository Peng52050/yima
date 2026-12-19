//! 词库、码表与输入方案的清单：随包的、用户导入的各有哪些，名字、条数、许可证。进词库页（或导入、移除）时扫一次，不每帧读盘。
//! 移除是挪进目录里的 `removed/`，不真删。

mod entry;
mod glossaries;
mod kind;
pub mod removal;

pub use glossaries::remove as remove_glossary;

#[cfg(all(test, target_os = "linux"))]
mod tests;

pub use entry::Entry;
pub use kind::Kind;

use std::path::{Path, PathBuf};

use yima_core::Language;
use yima_dictionary::import::code_words_scheme;
use yima_dictionary::{AuxCodeTable, CodeTable, Dictionary, aux_code_table_info};
use yima_platform::aux_schemes::{self, AuxSchemeEntry};
use yima_platform::code_schemes::{self, CodeSchemeEntry};
use yima_platform::shuangpin_schemes::{self, ShuangpinSchemeEntry};

use crate::i18n::{tr, tr_args};
use crate::system::paths;

#[derive(Debug, Clone, Default)]
pub struct Library {
    /// 随包基础词库：单字、读音与常用词都在里面；关掉（`[dictionaries] base`）只关词，单字照常出。
    pub base: Option<Entry>,

    pub domains: Vec<Entry>,

    pub dictionaries: Vec<Entry>,

    pub scheme_dictionaries: Vec<(
        yima_platform::scheme_dict_cache::Source,
        yima_platform::scheme_dict_cache::CacheState,
    )>,

    /// 导入的形码词库，名字后面带着给哪套方案。
    pub code_words: Vec<Entry>,

    pub bundled_codes: Vec<Entry>,

    pub codes: Vec<Entry>,

    /// `schemes/` 里的辅码方案（随包的与用户的），开关与 `codes/` 的码表同一项；不在设置里移除。
    pub aux_schemes: Vec<Entry>,

    /// 能选的形码方案（内置五笔与用户目录 `schemes/` 下的），只读描述、不读码表。
    pub code_schemes: Vec<CodeSchemeEntry>,

    /// 用户目录 `schemes/` 下的双拼方案（内置九套不在这里）。
    pub shuangpin_schemes: Vec<ShuangpinSchemeEntry>,

    /// 方案目录中被跳过的子目录诊断信息 `(文件夹名, 原因)`。
    pub scheme_diagnostics: Vec<(String, String)>,

    /// 从词库仓库下载、装在用户目录 `glossaries/` 里的释义表。
    pub glossaries: Vec<Entry>,

    /// 有释义表（随包的或下载的）的语言：学习语言选了没表的，「候选」页提示去下载。
    pub glossary_languages: Vec<Language>,
}

impl Library {
    pub fn scan() -> Self {
        Self::scan_for(&yima_platform::Config::default())
    }

    /// 冷启首屏最小扫描：只读输入方案元数据，跳过大词库、领域库与释义表（首次进入「词库/候选」页时再按需补扫）。
    pub fn scan_schemes_only(config: &yima_platform::Config) -> Self {
        let schemes_override = schemes_override_for(config);
        let code_schemes = scan_code_schemes_in(schemes_override.as_deref());
        let aux_schemes = scan_aux_schemes_in(schemes_override.as_deref());
        let shuangpin_schemes = scan_shuangpin_schemes_in(schemes_override.as_deref());
        let scheme_diagnostics = diagnose_schemes(
            schemes_override.as_deref(),
            &code_schemes,
            &aux_schemes,
            &shuangpin_schemes,
        );
        Self {
            aux_schemes,
            code_schemes,
            shuangpin_schemes,
            scheme_diagnostics,
            ..Self::default()
        }
    }

    pub fn scan_for(config: &yima_platform::Config) -> Self {
        let scan = |kind: Kind, dirs: Vec<PathBuf>| -> Vec<Entry> {
            dirs.iter()
                .flat_map(|dir| kind.list(dir))
                .map(|(stem, path)| entry(kind, stem, &path))
                .collect()
        };
        let schemes_override = schemes_override_for(config);
        let code_schemes = scan_code_schemes_in(schemes_override.as_deref());
        let aux_schemes = scan_aux_schemes_in(schemes_override.as_deref());
        let shuangpin_schemes = scan_shuangpin_schemes_in(schemes_override.as_deref());
        let scheme_diagnostics = diagnose_schemes(
            schemes_override.as_deref(),
            &code_schemes,
            &aux_schemes,
            &shuangpin_schemes,
        );
        Self {
            base: base_dictionary().map(|path| entry(Kind::Dictionary, "base".to_owned(), &path)),
            domains: scan(
                Kind::Dictionary,
                Kind::Dictionary.bundled_dir().into_iter().collect(),
            ),
            dictionaries: scan(Kind::Dictionary, Kind::Dictionary.user_dirs()),
            scheme_dictionaries: if cfg!(windows) {
                paths::user_dirs()
                    .map(|dirs| {
                        let local = dirs.custom().join("schemes");
                        let active = dirs.schemes_dir(&config.general.schemes_dir);
                        yima_platform::scheme_dict_cache::list_with_local(&active, &local)
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            },
            code_words: scan_code_words(&code_schemes),
            bundled_codes: scan(
                Kind::CodeTable,
                Kind::CodeTable.bundled_dir().into_iter().collect(),
            ),
            codes: scan(Kind::CodeTable, Kind::CodeTable.user_dirs()),
            aux_schemes,
            code_schemes,
            shuangpin_schemes,
            scheme_diagnostics,
            glossaries: glossaries::downloaded(),
            glossary_languages: glossaries::available(),
        }
    }

    /// 用户导入的那几本：词库、形码词库或码表（不含随包的）。
    pub fn imported(&self, kind: Kind) -> &[Entry] {
        match kind {
            Kind::Dictionary => &self.dictionaries,
            Kind::CodeWords => &self.code_words,
            Kind::CodeTable => &self.codes,
        }
    }

    /// 能选的辅码，与输入法挑的先后一致（见 `AuxCodeSources::options`）：随包的、导入的、方案；id 重了的只留前面那套。
    pub fn aux_options(&self) -> Vec<&Entry> {
        let mut options: Vec<&Entry> = Vec::new();
        for entry in self
            .bundled_codes
            .iter()
            .chain(&self.codes)
            .chain(&self.aux_schemes)
        {
            if !options.iter().any(|seen| seen.stem == entry.stem) {
                options.push(entry);
            }
        }
        options
    }

    /// 只重扫方案，切回窗口与进「输入」页时用。形码与双拼只读 `scheme.toml`；辅码方案要数条数，读一遍码表。
    pub fn rescan_schemes(&mut self) {
        self.rescan_schemes_for(&yima_platform::Config::default());
    }

    pub fn rescan_schemes_for(&mut self, config: &yima_platform::Config) {
        let schemes_override = schemes_override_for(config);
        self.aux_schemes = scan_aux_schemes_in(schemes_override.as_deref());
        self.code_schemes = scan_code_schemes_in(schemes_override.as_deref());
        self.shuangpin_schemes = scan_shuangpin_schemes_in(schemes_override.as_deref());
        self.scheme_diagnostics = diagnose_schemes(
            schemes_override.as_deref(),
            &self.code_schemes,
            &self.aux_schemes,
            &self.shuangpin_schemes,
        );
    }
}

pub(crate) fn preview_aux_sources() -> yima_platform::code_tables::AuxCodeSources {
    yima_platform::code_tables::AuxCodeSources {
        bundled_codes: Kind::CodeTable.bundled_dir(),
        user_codes: Kind::CodeTable.user_dir(),
        bundled_schemes: bundled_schemes(),
        user_dir: custom_dir(),
        schemes_dir: None,
    }
}

fn schemes_override_for(config: &yima_platform::Config) -> Option<PathBuf> {
    let raw = config.general.schemes_dir.trim();
    if raw.is_empty() {
        return None;
    }
    paths::user_dirs().map(|dirs| dirs.schemes_dir(raw))
}

fn diagnose_schemes(
    schemes_override: Option<&Path>,
    code_schemes: &[CodeSchemeEntry],
    aux_schemes: &[Entry],
    shuangpin_schemes: &[ShuangpinSchemeEntry],
) -> Vec<(String, String)> {
    let Some(dirs) = paths::user_dirs() else {
        return Vec::new();
    };
    let local_schemes = dirs.custom().join("schemes");
    let active_dir = schemes_override
        .map(Path::to_path_buf)
        .unwrap_or_else(|| local_schemes.clone());
    let mut recognized = std::collections::HashSet::new();
    for e in code_schemes {
        recognized.insert(e.id.clone());
    }
    for e in aux_schemes {
        recognized.insert(e.stem.clone());
    }
    for e in shuangpin_schemes {
        recognized.insert(e.id.clone());
    }
    yima_platform::scheme_manifest::SchemeManifest::diagnose_skipped_entries(
        &active_dir,
        &recognized,
        Some(&local_schemes),
    )
}

fn scan_aux_schemes_in(schemes_override: Option<&Path>) -> Vec<Entry> {
    aux_schemes::list_in(
        custom_dir().as_deref(),
        schemes_override,
        bundled_schemes().as_deref(),
    )
    .into_iter()
    .map(aux_scheme_entry)
    .collect()
}

fn aux_scheme_entry(scheme: AuxSchemeEntry) -> Entry {
    let table = AuxCodeTable::from_path(&scheme.table);
    if let Err(error) = &table {
        tracing::warn!(path = %scheme.table.display(), %error, "辅码方案的码表打不开");
    }
    Entry {
        stem: scheme.id,
        name: scheme.label,
        entries: table.as_ref().map_or(0, AuxCodeTable::len),
        license: scheme.meta.license,
        version: String::new(),
        broken: table.is_err(),
    }
}

fn scan_code_words(schemes: &[CodeSchemeEntry]) -> Vec<Entry> {
    let Some(dir) = Kind::CodeWords.user_dir() else {
        return Vec::new();
    };
    code_schemes::list_words(&dir)
        .into_iter()
        .map(|words| {
            let label = schemes
                .iter()
                .find(|entry| entry.id == words.scheme)
                .map_or(words.scheme.as_str(), |entry| entry.label.as_str());
            code_words_entry(words.stem, &words.path, label)
        })
        .collect()
}

/// 名字是「文件名（方案名）」：列表同时显示各方案的词库。
fn code_words_entry(stem: String, path: &Path, scheme: &str) -> Entry {
    let table = CodeTable::from_path(path);
    if let Err(error) = &table {
        tracing::warn!(path = %path.display(), %error, "形码词库打不开");
    }
    Entry {
        name: format!("{stem}（{scheme}）"),
        stem,
        entries: table.as_ref().map_or(0, CodeTable::len),
        license: String::new(),
        version: String::new(),
        broken: table.is_err(),
    }
}

fn scan_code_schemes_in(schemes_override: Option<&Path>) -> Vec<CodeSchemeEntry> {
    code_schemes::list_in(
        custom_dir().as_deref(),
        schemes_override,
        bundled_schemes().as_deref(),
    )
}

fn scan_shuangpin_schemes_in(schemes_override: Option<&Path>) -> Vec<ShuangpinSchemeEntry> {
    shuangpin_schemes::list_in(
        custom_dir().as_deref(),
        schemes_override,
        bundled_schemes().as_deref(),
    )
}

fn entry(kind: Kind, stem: String, path: &Path) -> Entry {
    match kind {
        Kind::Dictionary => {
            if yima_format::Container::is_qj(path) {
                match yima_format::Container::read_header_meta(path, yima_format::Kind::Dictionary)
                {
                    Ok((_flags, metadata)) => Entry {
                        name: if metadata.name.is_empty() {
                            stem.clone()
                        } else {
                            metadata.name
                        },
                        license: metadata.license,
                        version: metadata.version,
                        entries: usize::try_from(metadata.entries).unwrap_or(usize::MAX),
                        broken: false,
                        stem,
                    },
                    Err(error) => {
                        tracing::warn!(path = %path.display(), %error, "词库头信息打不开");
                        Entry {
                            name: stem.clone(),
                            stem,
                            entries: 0,
                            license: String::new(),
                            version: String::new(),
                            broken: true,
                        }
                    }
                }
            } else {
                match Dictionary::from_path(path) {
                    Ok(dictionary) => {
                        let metadata = dictionary.metadata();
                        Entry {
                            name: metadata.map_or_else(|| stem.clone(), |m| m.name.clone()),
                            license: metadata.map_or_else(String::new, |m| m.license.clone()),
                            version: metadata.map_or_else(String::new, |m| m.version.clone()),
                            entries: dictionary.len(),
                            broken: false,
                            stem,
                        }
                    }
                    Err(error) => {
                        tracing::warn!(path = %path.display(), %error, "词库打不开");
                        Entry {
                            name: stem.clone(),
                            stem,
                            entries: 0,
                            license: String::new(),
                            version: String::new(),
                            broken: true,
                        }
                    }
                }
            }
        }
        Kind::CodeWords => {
            let scheme = code_words_scheme(path).unwrap_or_default();
            code_words_entry(stem, path, &scheme)
        }
        Kind::CodeTable => {
            let info = aux_code_table_info(path);
            Entry {
                stem,
                name: info.name,
                entries: info.entries,
                license: info.license,
                version: String::new(),
                broken: info.broken,
            }
        }
    }
}

/// 随包的 `dicts` / `codes` 目录，与各平台输入法读的同一处：
/// macOS 在 `Yima.app/Contents/Resources/`（设置程序将来也装在包里，先找自己所在的包，再找装好的输入法），
/// 其他平台在随包根的 `data/generated/`；都找不到时用开发布局（仓库的 `data/generated/`）。
fn bundled_dir(name: &str) -> Option<PathBuf> {
    paths::mac_resources()
        .into_iter()
        .map(|dir| dir.join(name))
        .find(|dir| dir.is_dir())
        .or_else(|| paths::bundled(&format!("data/generated/{name}")))
}

/// 随包的形码方案目录，与各平台输入法读的同一处：macOS 在 `Resources/schemes/`，其他平台在随包根的 `data/generated/schemes/`。
fn bundled_schemes() -> Option<PathBuf> {
    paths::mac_resources()
        .into_iter()
        .map(|dir| dir.join(code_schemes::DIR))
        .find(|dir| dir.is_dir())
        .or_else(|| paths::bundled(&format!("data/generated/{}", code_schemes::DIR)))
}

/// 导入无读音词表时的参考词库：随包基础词库加随包领域词库，读不到的跳过（导入报告里会说到）。
pub fn reference_dictionaries() -> Vec<Dictionary> {
    let mut references = Vec::new();
    let mut read = |path: &Path| match Dictionary::from_path(path) {
        Ok(dictionary) => references.push(dictionary),
        Err(error) => tracing::warn!(path = %path.display(), %error, "参考词库打不开"),
    };
    if let Some(base) = base_dictionary() {
        read(&base);
    }
    if let Some(dir) = Kind::Dictionary.bundled_dir() {
        for (_, path) in Kind::Dictionary.list(&dir) {
            read(&path);
        }
    }
    references
}

/// 随包基础词库：macOS 在 `Resources/dict.qj`，其他平台在随包根的 `data/generated/dict.qj`。
fn base_dictionary() -> Option<PathBuf> {
    paths::mac_resources()
        .into_iter()
        .find_map(|dir| yima_format::find_compatible_file(&dir.join("dict.qj")))
        .or_else(|| paths::bundled("data/generated/dict.qj"))
}

/// 用户自己做的形码方案在这下面（`schemes/`），与输入法读的同一处。
fn custom_dir() -> Option<PathBuf> {
    paths::user_dirs().map(|dirs| dirs.custom())
}

/// 挪进它所在目录的 `removed/`；输入法看到文件没了会自己卸掉。
pub fn remove(kind: Kind, stem: &str) -> Result<(), String> {
    let (dir, path) = locate(kind, stem)?;
    let removed = dir.join("removed");
    std::fs::create_dir_all(&removed)
        .map_err(|error| tr_args("library.remove_failed", &[("error", &error)]))?;
    let name = path.file_name().ok_or(tr("library.bad_name"))?;
    std::fs::rename(&path, removed.join(name))
        .map_err(|error| tr_args("library.remove_failed", &[("error", &error)]))
}

/// 用户目录里的一本在哪：(所在目录, 文件)。
fn locate(kind: Kind, stem: &str) -> Result<(PathBuf, PathBuf), String> {
    kind.user_dirs()
        .into_iter()
        .find_map(|dir| {
            let (_, path) = kind.list(&dir).into_iter().find(|(name, _)| name == stem)?;
            Some((dir, path))
        })
        .ok_or_else(|| tr("library.gone").to_owned())
}

/// 把「我的词库」里的一本导出成 TSV，返回写了几条。
pub fn export_tsv(stem: &str, target: &Path) -> Result<usize, String> {
    let (_, path) = locate(Kind::Dictionary, stem)?;
    let failed =
        |error: &dyn std::fmt::Display| tr_args("library.export_failed", &[("error", error)]);
    let dictionary = Dictionary::from_path(&path).map_err(|error| failed(&error))?;
    let file = std::fs::File::create(target).map_err(|error| failed(&error))?;
    let mut out = std::io::BufWriter::new(file);
    let count = dictionary
        .write_tsv(&mut out)
        .map_err(|error| failed(&error))?;
    std::io::Write::flush(&mut out).map_err(|error| failed(&error))?;
    Ok(count)
}
