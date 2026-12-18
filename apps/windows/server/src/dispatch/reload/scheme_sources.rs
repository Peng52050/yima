//! 在后台验证选中方案的源文件，空闲时才整体应用已经装配好的数据。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant, SystemTime};

use yima_dictionary::{AuxCodeLookup, Dictionary};
use yima_platform::scheme_manifest::{MANIFEST_FILE, SchemeManifest, SchemeOverlay};
use yima_platform::{Config, PreparedScheme, Scheme, SchemeSlot, scheme_dict_cache};

use super::{DataDirs, Router};

const INTERVAL: Duration = Duration::from_secs(4);

type Snapshot = Vec<(PathBuf, Option<u64>)>;

#[derive(Default)]
pub(in crate::dispatch) struct SchemeSources {
    seen: Option<Snapshot>,
    last: Option<Instant>,
    pending: Option<mpsc::Receiver<Probe>>,
    worker: Option<mpsc::SyncSender<SchemeWatchJob>>,
}

struct SchemeWatchJob {
    config: Config,
    dirs: DataDirs,
    bundled: Option<PathBuf>,
    slot: SchemeSlot,
    code_loaded: bool,
    aux_loaded: bool,
    attached: bool,
    previous: Option<Snapshot>,
    reply: mpsc::SyncSender<Probe>,
}

type HashCache = HashMap<PathBuf, (Option<SystemTime>, u64, Option<u64>)>;

impl SchemeSources {
    pub(in crate::dispatch) fn clear_state(&mut self) {
        self.seen = None;
        self.last = None;
        self.pending = None;
    }

    fn ensure_worker(&mut self) -> Option<&mpsc::SyncSender<SchemeWatchJob>> {
        if self.worker.is_none() {
            let (tx, rx) = mpsc::sync_channel::<SchemeWatchJob>(2);
            std::thread::Builder::new()
                .name("yima-scheme-watch".into())
                .spawn(move || {
                    let mut hash_cache = HashCache::new();
                    while let Ok(job) = rx.recv() {
                        if let Some(out) = probe_with_cache(
                            job.config,
                            &job.dirs,
                            job.bundled.as_deref(),
                            &job.slot,
                            job.code_loaded,
                            job.aux_loaded,
                            job.attached,
                            job.previous.as_ref(),
                            &mut hash_cache,
                        ) {
                            let _ = job.reply.send(out);
                        }
                    }
                })
                .ok()?;
            self.worker = Some(tx);
        }
        self.worker.as_ref()
    }
}

struct Probe {
    seen: Snapshot,
    ready: Option<PreparedSources>,
}

pub(in crate::dispatch) struct PreparedSources {
    pub config: Config,
    pub scheme: PreparedScheme,
    pub aux: Vec<Arc<dyn AuxCodeLookup>>,
    pub implicit_aux: bool,
    pub extras: Option<Vec<Dictionary>>,
    pub phonetic_overlay: Option<SchemeOverlay>,
    pub code_overlay: Option<SchemeOverlay>,
}

impl Router {
    pub(super) fn poll_scheme_sources(&mut self) {
        if !self.engine.composition().is_empty() {
            return;
        }
        let Some(reload) = &mut self.reload else {
            return;
        };
        if let Some(pending) = &reload.scheme_sources.pending {
            let outcome = match pending.try_recv() {
                Ok(probe) => Some(probe),
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => None,
            };
            reload.scheme_sources.pending = None;
            if let Some(outcome) = outcome {
                reload.scheme_sources.seen = Some(outcome.seen);
                if let Some(ready) = outcome.ready {
                    self.apply_hot_scheme_sources(ready);
                }
                return;
            }
        }
        if reload
            .scheme_sources
            .last
            .is_some_and(|at| at.elapsed() < INTERVAL)
        {
            return;
        }
        let (send, receive) = mpsc::sync_channel(1);
        let config = reload.applied_scheme_config.clone();
        let dirs = reload.dirs.clone();
        let bundled = self.bundled_schemes.clone();
        let previous = reload.scheme_sources.seen.clone();
        let slot = self.scheme_slot.clone();
        let code_loaded = self.engine.code_scheme().is_some();
        let aux_loaded = !self.engine.aux_codes().is_empty();
        let attached = reload.scheme_dicts_active;
        let Some(tx) = reload.scheme_sources.ensure_worker().cloned() else {
            return;
        };
        reload.scheme_sources.last = Some(Instant::now());
        if tx
            .try_send(SchemeWatchJob {
                config,
                dirs,
                bundled,
                slot,
                code_loaded,
                aux_loaded,
                attached,
                previous,
                reply: send,
            })
            .is_ok()
        {
            reload.scheme_sources.pending = Some(receive);
        }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
#[allow(clippy::too_many_arguments)]
fn probe(
    config: Config,
    dirs: &DataDirs,
    bundled: Option<&Path>,
    slot: &SchemeSlot,
    code_loaded: bool,
    aux_loaded: bool,
    attached: bool,
    previous: Option<&Snapshot>,
) -> Option<Probe> {
    let mut cache = HashCache::new();
    probe_with_cache(
        config,
        dirs,
        bundled,
        slot,
        code_loaded,
        aux_loaded,
        attached,
        previous,
        &mut cache,
    )
}

#[allow(clippy::too_many_arguments)]
fn probe_with_cache(
    config: Config,
    dirs: &DataDirs,
    bundled: Option<&Path>,
    slot: &SchemeSlot,
    code_loaded: bool,
    aux_loaded: bool,
    attached: bool,
    previous: Option<&Snapshot>,
    hash_cache: &mut HashCache,
) -> Option<Probe> {
    let custom = dirs.user.as_ref().map(yima_platform::UserDirs::custom);
    let local_schemes = custom.as_ref().map(|root| root.join("schemes"));
    let schemes = dirs
        .user
        .as_ref()
        .map(|u| u.schemes_dir(&config.general.schemes_dir));
    let manifest = schemes
        .as_deref()
        .map(|s| SchemeManifest::load_with_local_overrides(s, local_schemes.as_deref()));
    let checked = schemes
        .as_deref()
        .map(SchemeManifest::load_checked)
        .transpose();
    let snapshot = source_snapshot_cached(
        &config,
        dirs,
        bundled,
        manifest.as_ref(),
        hash_cache,
    );
    if previous == Some(&snapshot) {
        return None;
    }
    let ready = match checked {
        Ok(_) => prepare(
            config.clone(),
            dirs,
            bundled,
            slot,
            code_loaded,
            aux_loaded,
            attached,
            custom.as_deref(),
            &manifest.unwrap_or_default(),
        ),
        Err(error) => {
            tracing::warn!(%error, "Invalid scheme catalog; keeping current scheme");
            None
        }
    };
    let now_manifest = schemes
        .as_deref()
        .map(|s| SchemeManifest::load_with_local_overrides(s, local_schemes.as_deref()));
    let current = source_snapshot_cached(&config, dirs, bundled, now_manifest.as_ref(), hash_cache);
    if current != snapshot {
        // 写入途中读到的不发布，也不把它记为已经尝试。
        return None;
    }
    Some(Probe {
        seen: snapshot,
        ready,
    })
}

fn selected_aux(config: &Config, dirs: &DataDirs) -> (yima_platform::AuxCodeConfig, bool) {
    let mut aux = config.aux_code.clone();
    let mut implicit = false;
    if !(aux.enabled && !aux.scheme.trim().is_empty())
        && let Some(id) = config.general.custom_shuangpin()
        && dirs
            .aux_sources_for(config)
            .options()
            .iter()
            .any(|(key, _)| *key == id)
    {
        aux.enabled = true;
        aux.scheme = id;
        implicit = true;
    }
    (aux, implicit)
}

#[allow(clippy::too_many_arguments)]
fn prepare(
    config: Config,
    dirs: &DataDirs,
    bundled: Option<&Path>,
    slot: &SchemeSlot,
    code_loaded: bool,
    aux_loaded: bool,
    attached: bool,
    custom: Option<&Path>,
    manifest: &SchemeManifest,
) -> Option<PreparedSources> {
    let scheme = slot.prepare_content(&config, custom, bundled, code_loaded);
    if config.general.code().is_some() && !scheme.has_usable_code() {
        return None;
    }
    let (aux_cfg, implicit_aux) = selected_aux(&config, dirs);
    let phonetic = config.general.scheme.trim();
    let phonetic = if phonetic.is_empty() {
        "pinyin"
    } else {
        phonetic
    };
    if !manifest.defaults_valid_for(phonetic)
        || config
            .general
            .code()
            .is_some_and(|id| !manifest.defaults_valid_for(&id))
        || (aux_cfg.enabled && !manifest.defaults_valid_for(aux_cfg.scheme.trim()))
    {
        return None;
    }
    let aux_sources = dirs.aux_sources_for(&config);
    let aux = aux_sources.load_current(&aux_cfg);
    if (aux_cfg.enabled && aux.is_empty() && (aux_loaded || implicit_aux))
        || (aux_cfg.enabled
            && aux_loaded
            && !aux_cfg.scheme.trim().is_empty()
            && !aux_sources
                .options()
                .iter()
                .any(|(id, _)| id == aux_cfg.scheme.trim()))
        || (scheme.pinyin() == Scheme::Custom
            && !scheme.has_custom_shuangpin()
            && (!implicit_aux || slot.shuangpin_label().is_some()))
    {
        return None;
    }

    let phonetic_overlay = config
        .general
        .scheme()
        .is_on()
        .then(|| manifest.overlay_for(phonetic).cloned())
        .flatten();
    let code_overlay = config
        .general
        .code()
        .and_then(|id| manifest.overlay_for(&id).cloned());
    let declaration = manifest
        .find(phonetic, yima_platform::aux_schemes::KIND)
        .or_else(|| manifest.find(phonetic, yima_platform::shuangpin_schemes::KIND))
        .or_else(|| {
            manifest.schemes.iter().find(|s| {
                s.id.trim() == phonetic
                    && !s.kind.trim().eq_ignore_ascii_case(yima_platform::code_schemes::KIND)
            })
        })
        .filter(|entry| config.general.scheme().is_on() && !entry.dicts.is_empty());
    let extras = if let Some(declaration) = declaration {
        let user = dirs.user.as_ref()?;
        let root = user.schemes_dir(&config.general.schemes_dir);
        let source_paths = declaration.resolve_dict_paths(&root);
        // 不把缺失或损坏的附件当成用户删除了清单项。
        let expected = declaration
            .dicts
            .iter()
            .map(|path| path.trim())
            .filter(|path| !path.is_empty())
            .collect::<std::collections::BTreeSet<_>>()
            .len();
        if source_paths.len() != expected {
            return None;
        }
        let local_schemes = user.custom().join("schemes");
        let dir = if yima_platform::code_schemes::is_single_scheme_root(&root, Some(&local_schemes))
            && root.file_name().and_then(|n| n.to_str()) == Some(phonetic)
        {
            yima_platform::code_schemes::unwrap_single_scheme_dir(&root)
        } else {
            declaration
                .resolve_path(&root)
                .filter(|path| path.is_dir())
                .map(|path| yima_platform::code_schemes::unwrap_single_scheme_dir(&path))
                .unwrap_or_else(|| root.join(phonetic))
        };
        let build_dir = user.scheme_build_dir(phonetic, &dir);
        let name = if declaration.name.trim().is_empty() {
            phonetic
        } else {
            &declaration.name
        };
        let mut tables = Vec::with_capacity(source_paths.len());
        for source in source_paths {
            let mut dict = scheme_dict_cache::Source {
                scheme_name: name.to_owned(),
                scheme_dir: dir.clone(),
                source,
            }
            .load_current_in(&build_dir)
            .ok()?;
            dict.set_user(true);
            tables.push(dict);
        }
        Some(tables)
    } else if attached {
        Some(Vec::new())
    } else {
        None
    };
    Some(PreparedSources {
        config,
        scheme,
        aux,
        implicit_aux,
        extras,
        phonetic_overlay,
        code_overlay,
    })
}

fn source_snapshot_cached(
    config: &Config,
    dirs: &DataDirs,
    bundled: Option<&Path>,
    manifest: Option<&SchemeManifest>,
    hash_cache: &mut HashCache,
) -> Snapshot {
    use yima_platform::{code_schemes, code_tables::AuxSource};
    let mut paths = Vec::new();
    let custom = dirs.user.as_ref().map(yima_platform::UserDirs::custom);
    let schemes_override = dirs.user.as_ref().and_then(|u| {
        (!config.general.schemes_dir.trim().is_empty())
            .then(|| u.schemes_dir(&config.general.schemes_dir))
    });
    if let Some(root) = &custom {
        let schemes = schemes_override
            .clone()
            .unwrap_or_else(|| root.join("schemes"));
        paths.push(schemes.join(MANIFEST_FILE));
        for id in [
            config.general.custom_shuangpin(),
            config.general.code(),
            Some(config.aux_code.scheme.trim().to_owned()),
        ]
        .into_iter()
        .flatten()
        {
            if !code_schemes::is_valid_id(&id) {
                continue;
            }
            let dir = manifest
                .iter()
                .flat_map(|catalog| &catalog.schemes)
                .find(|entry| entry.id == id)
                .and_then(|entry| entry.resolve_path(&schemes))
                .unwrap_or_else(|| schemes.join(&id));
            if dir.is_file() {
                paths.push(dir);
            } else {
                selected_tree(&dir, &mut paths, 0);
            }
        }
        let phonetic = config.general.scheme.trim();
        if let Some(catalog) = manifest {
            let phonetic = if phonetic.is_empty() {
                "pinyin"
            } else {
                phonetic
            };
            let shape = config.general.code();
            for entry in &catalog.schemes {
                if entry.id == phonetic
                    || shape.as_deref() == Some(entry.id.as_str())
                    || config.aux_code.scheme.trim() == entry.id
                {
                    paths.extend(entry.resolve_dict_paths(&schemes));
                    paths.extend(entry.resolve_defaults_path(&schemes));
                }
            }
        }
    }
    if let Some(id) = config.general.code()
        && let Some(entry) =
            code_schemes::find_in(&id, custom.as_deref(), schemes_override.as_deref(), bundled)
    {
        paths.extend(entry.source_files().map(Path::to_path_buf));
    }
    let (aux, _) = selected_aux(config, dirs);
    let options = dirs.aux_sources_for(config).options();
    if let Some(id) = aux.pick(options.iter().map(|(id, _)| id.as_str()))
        && let Some((_, source)) = options.iter().find(|(key, _)| key == id)
    {
        paths.push(match source {
            AuxSource::File(path) => path.clone(),
            AuxSource::Scheme(entry) => entry.table.clone(),
        });
    }
    paths.sort();
    paths.dedup();
    paths
        .into_iter()
        .map(|path| {
            let meta = std::fs::metadata(&path)
                .ok()
                .map(|m| (m.modified().ok(), m.len()));
            let content = match meta {
                Some((mtime, len)) => {
                    if let Some((cached_mtime, cached_len, cached_hash)) = hash_cache.get(&path)
                        && *cached_mtime == mtime
                        && *cached_len == len
                    {
                        *cached_hash
                    } else {
                        let hash = scheme_dict_cache::content_fingerprint(&path).ok();
                        hash_cache.insert(path.clone(), (mtime, len, hash));
                        hash
                    }
                }
                None => {
                    hash_cache.remove(&path);
                    None
                }
            };
            (path, content)
        })
        .collect()
}

/// 只观察选中方案的源，不让生成物或备份引发自重载。
fn selected_tree(dir: &Path, paths: &mut Vec<PathBuf>, height: usize) {
    if height >= 8 {
        return;
    }

    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir()
                && path
                    .file_name()
                    .is_some_and(|name| name != "build" && name != "public")
            {
                selected_tree(&path, paths, height + 1);
            } else if kind.is_file()
                && path
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|extension| {
                        matches!(
                            extension,
                            "toml" | "yaml" | "yml" | "tsv" | "txt" | "ym" | "qj"
                        )
                    })
            {
                paths.push(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_result_waits_for_composition_to_finish() {
        let root = std::env::temp_dir().join(format!("yima-scheme-idle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let user = yima_platform::UserDirs::at(root.clone());
        user.prepare();
        let dir = user.custom().join("schemes/idle-shape");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("scheme.toml"), "type = \"code\"").unwrap();
        let table = dir.join("table.tsv");
        std::fs::write(&table, "甲\tabc\t1\n").unwrap();
        let path = root.join("config.toml");
        std::fs::write(
            &path,
            "[general]\nscheme = \"none\"\ncode = \"idle-shape\"\n",
        )
        .unwrap();
        let cfg = Config::load(&path).unwrap();
        let dirs = DataDirs {
            user: Some(user),
            ..Default::default()
        };
        let mut router = Router::new(
            yima_core::Engine::new(Dictionary::default()),
            super::super::super::RouterConfig::from(&cfg),
        );
        router.watch_config(&cfg, path, root.clone(), dirs);
        router.configure_schemes(&cfg, None);
        std::fs::write(&table, "乙\tabc\t1\n").unwrap();

        router.poll_scheme_sources();
        assert!(
            router
                .reload
                .as_ref()
                .unwrap()
                .scheme_sources
                .pending
                .is_some()
        );
        router.engine.push('a');
        router.poll_scheme_sources();
        assert_eq!(
            router.engine.code_table().unwrap().lookup("abc", 4)[0].text,
            "甲"
        );
        assert!(
            router
                .reload
                .as_ref()
                .unwrap()
                .scheme_sources
                .pending
                .is_some()
        );

        router.engine.clear();
        let deadline = Instant::now() + Duration::from_secs(3);
        while router
            .reload
            .as_ref()
            .unwrap()
            .scheme_sources
            .pending
            .is_some()
        {
            assert!(Instant::now() < deadline, "background job never finished");
            router.poll_scheme_sources();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            router.engine.code_table().unwrap().lookup("abc", 4)[0].text,
            "乙"
        );

        // 即使结果已经在通道里等待，显式切至另一方案也会丢弃旧通道。
        let through = probe(
            cfg.clone(),
            &router.reload.as_ref().unwrap().dirs,
            None,
            &router.scheme_slot,
            true,
            false,
            false,
            None,
        )
        .unwrap();
        let (sender, receiver) = mpsc::channel();
        sender.send(through).unwrap();
        router.reload.as_mut().unwrap().scheme_sources.pending = Some(receiver);
        let other = Config::default();
        router.reload_schemes(&other);
        assert!(
            router
                .reload
                .as_ref()
                .unwrap()
                .scheme_sources
                .pending
                .is_none()
        );
        assert!(router.engine.code_scheme().is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn content_rebuild_updates_candidates_and_never_installs_a_broken_descriptor() {
        let root = std::env::temp_dir().join(format!("yima-scheme-probe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let user = yima_platform::UserDirs::at(root.clone());
        user.prepare();
        let dir = user.custom().join("schemes/local-shape");
        std::fs::create_dir_all(&dir).unwrap();
        let table = dir.join("table.tsv");
        let descriptor = dir.join("scheme.toml");
        std::fs::write(&descriptor, "type = \"code\"\nname = \"local-shape\"\n").unwrap();
        std::fs::write(&table, "甲\tabc\t1\n").unwrap();
        let words = dir.join("words.tsv");
        std::fs::write(&words, "词组\txyz\t1\n").unwrap();
        std::fs::write(
            dir.parent().unwrap().join(MANIFEST_FILE),
            "[[scheme]]\nid = \"local-shape\"\ntype = \"code\"\ndicts = [\"words.tsv\"]\n",
        )
        .unwrap();
        let path = root.join("config.toml");
        std::fs::write(
            &path,
            "[general]\nscheme = \"none\"\ncode = \"local-shape\"\n",
        )
        .unwrap();
        let config = Config::load(&path).unwrap();
        let dirs = DataDirs {
            user: Some(user),
            ..Default::default()
        };
        let mut slot = SchemeSlot::default();
        let mut engine = yima_core::Engine::new(Dictionary::default());
        let first = probe(
            config.clone(),
            &dirs,
            None,
            &slot,
            false,
            false,
            false,
            None,
        )
        .unwrap();
        slot.apply_prepared(&mut engine, first.ready.unwrap().scheme);
        let output = dir.join("build");
        let count = || {
            std::fs::read_dir(&output)
                .unwrap()
                .flatten()
                .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "ym"))
                .count()
        };
        assert!(output.join("local-shape.ym").is_file());
        assert_eq!(count(), 1);
        assert_eq!(engine.code_table().unwrap().lookup("abc", 5)[0].text, "甲");
        assert!(
            probe(
                config.clone(),
                &dirs,
                None,
                &slot,
                true,
                false,
                false,
                Some(&first.seen)
            )
            .is_none()
        );

        let mtime = std::fs::metadata(&table).unwrap().modified().unwrap();
        std::fs::write(&table, "乙\tabc\t1\n").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&table)
            .unwrap()
            .set_modified(mtime)
            .unwrap();
        let second = probe(
            config.clone(),
            &dirs,
            None,
            &slot,
            true,
            false,
            false,
            Some(&first.seen),
        )
        .unwrap();
        slot.apply_prepared(&mut engine, second.ready.unwrap().scheme);
        assert_eq!(count(), 2);
        assert_eq!(engine.code_table().unwrap().lookup("abc", 5)[0].text, "乙");

        std::fs::write(&words, "malformed").unwrap();
        let invalid_words = probe(
            config.clone(),
            &dirs,
            None,
            &slot,
            true,
            false,
            false,
            Some(&second.seen),
        )
        .unwrap();
        assert!(invalid_words.ready.is_none());
        assert_eq!(
            engine.code_table().unwrap().lookup("xyz", 5)[0].text,
            "词组"
        );
        std::fs::write(&words, "词组\txyz\t1\n").unwrap();

        std::fs::write(&descriptor, "name = [").unwrap();
        let invalid = probe(
            config.clone(),
            &dirs,
            None,
            &slot,
            true,
            false,
            false,
            Some(&second.seen),
        )
        .unwrap();
        assert!(invalid.ready.is_none());
        assert_eq!(count(), 2);
        assert_eq!(engine.code_table().unwrap().lookup("abc", 5)[0].text, "乙");
        assert!(
            probe(
                config.clone(),
                &dirs,
                None,
                &slot,
                true,
                false,
                false,
                Some(&invalid.seen)
            )
            .is_none()
        );
        std::fs::write(
            &descriptor,
            "type = \"code\"\nfixed3_table = \"three.tsv\"\n",
        )
        .unwrap();
        let missing = probe(
            config.clone(),
            &dirs,
            None,
            &slot,
            true,
            false,
            false,
            Some(&invalid.seen),
        )
        .unwrap();
        assert!(missing.ready.is_none());
        std::fs::write(dir.join("three.tsv"), "丙\txyz\t1\n").unwrap();
        let repaired = probe(
            config,
            &dirs,
            None,
            &slot,
            true,
            false,
            false,
            Some(&missing.seen),
        )
        .unwrap();
        assert!(repaired.ready.is_some());
        let _ = std::fs::remove_dir_all(root);
    }
}
