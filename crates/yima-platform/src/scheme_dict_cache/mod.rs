//! 内容寻址的方案附加词库缓存；保留同源的上个可用版本。

pub(crate) mod managed;
pub mod rime_tree;

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use yima_dictionary::{Dictionary, DictionaryError};
use yima_format::{FORMAT_VERSION, Kind, remove_replaced_owned_cache_with_section};

use managed::{ManagedCache, real_dir, real_file};

/// 旧版目录用于回退；只在新文件正文完全一致后删除同内容旧 .qj。
const LEGACY_CACHE_REVISION: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheState {
    Direct,
    Ready,
    Missing,
    Previous,
    Invalid,
}

/// 一项方案附加词库，可直接展示或从同一来源重编。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub scheme_name: String,
    pub scheme_dir: PathBuf,
    pub source: PathBuf,
}

impl Source {
    pub fn name(&self) -> &str {
        let file = self
            .source
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("dict");
        [
            ".dict.yaml",
            ".yaml",
            ".yml",
            ".tsv",
            ".txt",
            ".scel",
            ".qjz",
            ".qj",
            ".ym",
        ]
        .iter()
        .find_map(|suffix| file.strip_suffix(suffix))
        .unwrap_or(file)
    }

    pub fn is_precompiled(&self) -> bool {
        self.source
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(yima_format::is_dict_ext)
    }

    #[cfg(test)]
    pub(crate) fn managed(&self) -> ManagedCache {
        self.managed_in(None)
    }

    fn managed_in(&self, build_dir: Option<&Path>) -> ManagedCache {
        let name = display_name(&self.scheme_dir, &self.scheme_name, "scheme");
        match build_dir {
            Some(build) => {
                ManagedCache::with_build_dir(build.to_path_buf(), &self.scheme_dir, &self.source, "dict", &name)
            }
            None => ManagedCache::new(&self.scheme_dir, &self.source, "dict", &name),
        }
    }

    #[cfg(test)]
    pub(crate) fn legacy_directory(&self) -> PathBuf {
        self.legacy_directory_in(None)
    }

    fn legacy_directory_in(&self, build_dir: Option<&Path>) -> PathBuf {
        let identity = self
            .source
            .canonicalize()
            .unwrap_or_else(|_| self.source.clone());
        let identifier = yima_format::hash::stable_hash(&identity.to_string_lossy());
        let base = build_dir
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.scheme_dir.join("build"));
        base.join(format!(
            "scheme-dict-v{LEGACY_CACHE_REVISION}-qj{FORMAT_VERSION}"
        ))
        .join(format!("{identifier:016x}"))
    }

    pub fn status(&self) -> CacheState {
        self.status_with_build(None)
    }

    pub fn status_in(&self, build_dir: &Path) -> CacheState {
        self.status_with_build(Some(build_dir))
    }

    fn status_with_build(&self, build_dir: Option<&Path>) -> CacheState {
        if self.is_precompiled() {
            return if Dictionary::open_qj(&self.source).is_ok() {
                CacheState::Direct
            } else {
                CacheState::Invalid
            };
        }
        let Ok(content) = content_fingerprint(&self.source) else {
            return if self.last_valid_in(build_dir).is_some() {
                CacheState::Previous
            } else {
                CacheState::Invalid
            };
        };
        let files = self.managed_in(build_dir).versions(Some(content));
        if load_valid(&files).is_some() {
            CacheState::Ready
        } else if self.last_valid_in(build_dir).is_some() {
            CacheState::Previous
        } else if files.is_empty() {
            CacheState::Missing
        } else {
            CacheState::Invalid
        }
    }

    /// 优先装同内容的版本；若构建失败，保留并只回退这个源路径的上版。
    pub fn load(&self) -> Result<Dictionary, DictionaryError> {
        self.load_with_build(None)
    }

    pub fn load_in(&self, build_dir: &Path) -> Result<Dictionary, DictionaryError> {
        self.load_with_build(Some(build_dir))
    }

    fn load_with_build(&self, build_dir: Option<&Path>) -> Result<Dictionary, DictionaryError> {
        if self.is_precompiled() {
            return Dictionary::open_qj(&self.source);
        }
        self.load_current_with_build(build_dir)
            .or_else(|error| self.last_valid_in(build_dir).ok_or(error))
    }

    /// 整套方案后台热重载时不能将单个旧版回退视为构建成功。
    pub fn load_current(&self) -> Result<Dictionary, DictionaryError> {
        self.load_current_with_build(None)
    }

    pub fn load_current_in(&self, build_dir: &Path) -> Result<Dictionary, DictionaryError> {
        self.load_current_with_build(Some(build_dir))
    }

    fn load_current_with_build(
        &self,
        build_dir: Option<&Path>,
    ) -> Result<Dictionary, DictionaryError> {
        if self.is_precompiled() {
            return open_nonempty(&self.source);
        }
        content_fingerprint(&self.source)
            .map_err(DictionaryError::from)
            .and_then(|content| {
                if let Some((path, dict)) = self.managed_in(build_dir).load_current(content, |path| {
                    open_nonempty(path).map(|dict| (path.to_owned(), dict))
                }) {
                    self.cleanup_legacy_in(build_dir, content, &path);
                    Ok(dict)
                } else {
                    self.build_in(build_dir, content)
                }
            })
    }

    /// 手工重建严格报告当前版本错误；不将上版回退误报为重建成功。
    pub fn rebuild(&self) -> Result<(), DictionaryError> {
        if self.is_precompiled() {
            return Ok(());
        }
        self.build_in(None, content_fingerprint(&self.source)?).map(drop)
    }

    /// 在指定的 `build_dir`（如本地 `user/schemes/<id>/build`）中重建缓存，避免写入外部方案目录。
    pub fn rebuild_in(&self, build_dir: &Path) -> Result<(), DictionaryError> {
        if self.is_precompiled() {
            return Ok(());
        }
        self.build_in(Some(build_dir), content_fingerprint(&self.source)?)
            .map(drop)
    }

    fn build_in(
        &self,
        build_dir: Option<&Path>,
        content: u64,
    ) -> Result<Dictionary, DictionaryError> {
        let (dict, path) = self.managed_in(build_dir).publish(
            content,
            |staging| {
                let imported = yima_dictionary::import::import(&self.source, staging)?;
                if content_fingerprint(&self.source)? != content {
                    return Err(DictionaryError::Corrupt("changed scheme dictionary source"));
                }
                Ok(imported.path)
            },
            |path| open_nonempty(path).map(|dict| (dict, path.to_owned())),
        )?;
        self.cleanup_legacy_in(build_dir, content, &path);
        Ok(dict)
    }

    fn cleanup_legacy_in(&self, build_dir: Option<&Path>, content: u64, published: &Path) {
        let dir = self.legacy_directory_in(build_dir);
        // 不跟随符号链接或 Windows junction；用户的独立 .qj 不在这个精确的目录与版本路径。
        if !dir.ancestors().take(4).all(real_dir) {
            return;
        }
        let stem = format!("src-{content:016x}");
        for legacy in self.legacy_versions_in(build_dir) {
            let owned = legacy
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_suffix(".qj"))
                .and_then(|name| name.rsplit_once('-'))
                .is_some_and(|(base, generation)| {
                    base == stem && (25..=56).contains(&generation.len()) && is_hex(generation)
                });
            if owned && real_file(&legacy) {
                let _ = remove_replaced_owned_cache_with_section(
                    &legacy,
                    published,
                    Kind::Dictionary,
                    managed::TAG,
                    |path| open_nonempty(path).map(drop),
                );
            }
        }
        // 不扫其他源或版本，也不递归删含有用户文件的目录。
        if fs::remove_dir(&dir).is_ok()
            && let Some(parent) = dir.parent()
        {
            let _ = fs::remove_dir(parent);
        }
    }

    fn last_valid_in(&self, build_dir: Option<&Path>) -> Option<Dictionary> {
        load_valid(&self.managed_in(build_dir).versions(None))
            .or_else(|| load_valid(&self.legacy_versions_in(build_dir)))
    }

    fn legacy_versions_in(&self, build_dir: Option<&Path>) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(self.legacy_directory_in(build_dir)) else {
            return Vec::new();
        };
        let mut candidates = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let generated = entry.file_name().to_str().is_some_and(|name| {
                name.strip_suffix(".ym")
                    .or_else(|| name.strip_suffix(".qj"))
                    .is_some_and(|name| {
                        let Some((stem, generation)) = name.rsplit_once('-') else {
                            return false;
                        };
                        let valid = stem
                            .strip_prefix("src-")
                            .is_some_and(|hash| hash.len() == 16 && is_hex(hash));
                        valid && !generation.is_empty() && is_hex(generation)
                    })
            });
            if generated
                && entry.file_type().is_ok_and(|kind| kind.is_file())
                && let Ok(modified) = entry.metadata().and_then(|meta| meta.modified())
            {
                candidates.push((modified, path));
            }
        }
        candidates.sort_unstable_by(|a, b| b.cmp(a));
        candidates.into_iter().map(|(_, path)| path).collect()
    }
}

fn open_nonempty(path: &Path) -> Result<Dictionary, DictionaryError> {
    let dictionary = Dictionary::open_qj(path)?;
    if dictionary.is_empty() {
        return Err(DictionaryError::Corrupt("empty scheme dictionary cache"));
    }
    Ok(dictionary)
}

fn load_valid(paths: &[PathBuf]) -> Option<Dictionary> {
    paths.iter().find_map(|path| open_nonempty(path).ok())
}

fn is_hex(s: &str) -> bool {
    s.bytes().all(|ch| ch.is_ascii_hexdigit())
}

/// 分块计算稳定内容摘要；同长、同 mtime 的替换也会改变版本。
pub fn content_fingerprint(path: &Path) -> io::Result<u64> {
    let mut input = File::open(path)?;
    let mut buffer = [0; 64 * 1024];
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    loop {
        let len = input.read(&mut buffer)?;
        if len == 0 {
            return Ok(hash);
        }
        for byte in &buffer[..len] {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
}

fn display_name(dir: &Path, manifest_name: &str, id: &str) -> String {
    #[derive(serde::Deserialize)]
    struct Name {
        name: Option<String>,
    }

    let name = manifest_name.trim();
    if !name.is_empty() {
        return name.to_owned();
    }
    if let Ok(raw) = fs::read_to_string(dir.join("scheme.toml"))
        && let Ok(Name { name: Some(name) }) = toml::from_str(&raw)
        && !name.trim().is_empty()
    {
        return name.trim().to_owned();
    }
    dir.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(id)
        .to_owned()
}

/// 从当前可见方案清单读取有效路径；源词库不在 build 目录里。
pub fn list(root: &Path) -> Vec<Source> {
    list_with_local(root, root)
        .into_iter()
        .map(|(source, _)| source)
        .collect()
}

/// 读取当前方案与局部覆写下的全部附加词库，并返回各条对应的状态。
pub fn list_with_local(root: &Path, local_schemes_root: &Path) -> Vec<(Source, CacheState)> {
    crate::scheme_manifest::SchemeManifest::load_with_local_overrides(
        root,
        Some(local_schemes_root),
    )
    .schemes
    .iter()
    .filter(|scheme| {
        scheme.matches_kind(crate::aux_schemes::KIND)
            || scheme.matches_kind(crate::shuangpin_schemes::KIND)
    })
    .flat_map(|scheme| {
        let id = scheme.id.trim();
        let dir = if crate::code_schemes::is_single_scheme_root(root, Some(local_schemes_root)) {
            crate::code_schemes::unwrap_single_scheme_dir(root)
        } else {
            scheme
                .resolve_path(root)
                .filter(|p| p.is_dir())
                .map(|p| crate::code_schemes::unwrap_single_scheme_dir(&p))
                .unwrap_or_else(|| root.join(id))
        };
        let external = !crate::user_dirs::UserDirs::same_path(root, local_schemes_root);
        let build_dir = if external {
            local_schemes_root.join(id).join("build")
        } else {
            dir.join("build")
        };
        let scheme_name = display_name(&dir, &scheme.name, &scheme.id);
        scheme
            .resolve_dict_paths(root)
            .into_iter()
            .map(move |source| {
                let src = Source {
                    scheme_name: scheme_name.clone(),
                    scheme_dir: dir.clone(),
                    source,
                };
                let state = src.status_in(&build_dir);
                (src, state)
            })
    })
    .collect()
}

#[cfg(test)]
mod tests;
