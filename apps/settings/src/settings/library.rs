//! 词库导入完成后的收尾，升级后补下词库。

use yima_download::Item;

use super::Settings;

use crate::i18n::{tr, tr_args};
use crate::jobs::download::notify;
use crate::jobs::import::{CodeTarget, Report};
use crate::library::{Kind, Library};

impl Settings {
    pub(super) fn preview_dictionary_removal(&mut self, kind: Kind, stem: &str, downloaded: bool) {
        self.dictionary_removal = None;
        match crate::library::removal::Removal::find(kind, stem, downloaded) {
            Ok(preview) => self.dictionary_removal = Some(preview),
            Err(error) => self.notice = Some(("dict-removal", error)),
        }
    }

    pub(super) fn learned_word_locations(&self) -> String {
        let Some(dirs) = crate::system::paths::user_dirs() else {
            return tr("common.no_data_dir").to_owned();
        };
        let root = dirs.learning();
        let mut names = vec![
            "user-words.tsv".to_owned(),
            "user-code-words.tsv".to_owned(),
            "user_words.dict.yaml".to_owned(),
        ];
        if let Ok(entries) = std::fs::read_dir(&root) {
            let mut extra: Vec<String> = entries
                .filter_map(Result::ok)
                .filter_map(|entry| {
                    let name = entry.file_name().to_str()?.to_owned();
                    (name != "user_words.dict.yaml" && yima_core::is_user_words_yaml_name(&name))
                        .then_some(name)
                })
                .collect();
            extra.sort();
            names.extend(extra);
        }
        names
            .iter()
        .map(|name| {
            let path = root.join(name);
            let count = crate::library::removal::learned_record_count(&path).map_or_else(
                |_| tr("library.count_unknown").to_owned(),
                |n| n.to_string(),
            );
            let path = path.display();
            tr_args(
                "library.learned_file",
                &[("path", &path), ("count", &count)],
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
    }

    /// 当前激活自定义方案目录与 ID（支持外部 `schemes_dir`、单方案根目录及 `schemes.toml` `path` 映射，优先形码其次双拼）。
    pub(crate) fn active_scheme_dir(&self) -> Option<(String, std::path::PathBuf)> {
        let dirs = crate::system::paths::user_dirs()?;
        let local_schemes = dirs.root().join("schemes");
        let schemes = dirs.schemes_dir(&self.config.general.schemes_dir);
        let manifest = yima_platform::scheme_manifest::SchemeManifest::load_with_local_overrides(
            &schemes,
            Some(&local_schemes),
        );
        let resolve = |id: &str| -> Option<std::path::PathBuf> {
            if yima_platform::code_schemes::is_single_scheme_root(&schemes, Some(&local_schemes))
                && schemes.file_name().and_then(|n| n.to_str()) == Some(id)
            {
                let dir = yima_platform::code_schemes::unwrap_single_scheme_dir(&schemes);
                return dir.is_dir().then_some(dir);
            }
            if let Some(m) = manifest.schemes.iter().find(|s| s.id.trim() == id)
                && let Some(p) = m.resolve_path(&schemes)
                && p.is_dir()
            {
                return Some(yima_platform::code_schemes::unwrap_single_scheme_dir(&p));
            }
            let direct = schemes.join(id);
            if direct.is_dir() {
                return Some(yima_platform::code_schemes::unwrap_single_scheme_dir(&direct));
            }
            None
        };
        if let Some(id) = self.config.general.code()
            && let Some(dir) = resolve(&id)
        {
            return Some((id, dir));
        }
        if let Some(id) = self.config.general.custom_shuangpin()
            && let Some(dir) = resolve(&id)
        {
            return Some((id, dir));
        }
        None
    }

    pub(super) fn refresh_scheme_dict_plan(&mut self) {
        self.scheme_dict_plan = self.active_scheme_dir().map(|(id, dir)| {
            let ovr = crate::system::paths::user_dirs().and_then(|dirs| {
                dirs.is_external_scheme_dir(&dir)
                    .then(|| dirs.scheme_override_toml_dir(&id, &dir))
            });
            yima_platform::scheme_dict_cache::rime_tree::discover_scheme_dict_plan_with_override(
                &dir,
                ovr.as_deref(),
            )
        });
    }

    pub(super) fn save_and_deploy_scheme_dicts(&mut self) {
        let Some((id, dir)) = self.active_scheme_dir() else {
            return;
        };
        let Some(dirs) = crate::system::paths::user_dirs() else {
            self.notice = Some(("scheme_dict_mgr", tr("common.no_data_dir").to_owned()));
            return;
        };
        let Some(plan) = self.scheme_dict_plan.as_ref() else {
            return;
        };
        let selected: Vec<String> = plan
            .items
            .iter()
            .filter(|item| item.enabled)
            .map(|item| item.rel_path.clone())
            .collect();
        let toml_dir = dirs.scheme_override_toml_dir(&id, &dir);
        let build_dir = dirs.scheme_build_dir(&id, &dir);
        let ovr_dir = dirs
            .is_external_scheme_dir(&dir)
            .then(|| toml_dir.as_path());
        if let Err(err) =
            yima_platform::scheme_dict_cache::rime_tree::save_scheme_dict_selection_in(
                &toml_dir,
                &id,
                &selected,
                plan.independent_dict,
            )
        {
            self.notice = Some((
                "scheme_dict_mgr",
                tr_args("dictionaries.scheme_dicts_failed", &[("error", &err)]),
            ));
            return;
        }
        let scheme_name = self
            .library
            .code_schemes
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.label.clone())
            .unwrap_or_else(|| id.clone());
        let local_schemes = dirs.root().join("schemes");
        match yima_platform::scheme_dict_cache::rime_tree::compile_scheme_rime_bundle_in(
            &local_schemes,
            &dir,
            &build_dir,
            ovr_dir,
            &id,
        ) {
            Ok(stats) => {
                let _ = yima_platform::deploy::send_reload_binaries();
                self.dirty_deploy =
                    yima_platform::deploy::check_dirty_for(&dirs, &self.config).dirty_items;
                self.refresh_scheme_dict_plan();
                self.library = Library::scan_for(&self.config);
                self.notice = Some((
                    "scheme_dict_mgr",
                    tr_args(
                        "dictionaries.scheme_dicts_saved",
                        &[
                            ("name", &scheme_name),
                            ("lexicon", &stats.lexicon_entries),
                            ("shortcodes", &stats.shortcodes_entries),
                            ("semicolons", &stats.semicolon_entries),
                            ("aux", &stats.aux_entries),
                        ],
                    ),
                ));
            }
            Err(err) => {
                self.notice = Some((
                    "scheme_dict_mgr",
                    tr_args("dictionaries.scheme_dicts_failed", &[("error", &err)]),
                ));
            }
        }
    }

    pub(super) fn reset_scheme_dicts_default(&mut self) {
        let Some((id, dir)) = self.active_scheme_dir() else {
            return;
        };
        let toml_dir = crate::system::paths::user_dirs()
            .map(|dirs| dirs.scheme_override_toml_dir(&id, &dir))
            .unwrap_or(dir);
        match yima_platform::scheme_dict_cache::rime_tree::reset_scheme_dict_selection(&toml_dir) {
            Ok(()) => {
                self.refresh_scheme_dict_plan();
                self.notice = Some((
                    "scheme_dict_mgr",
                    tr("dictionaries.scheme_dicts_reset_ok").to_owned(),
                ));
            }
            Err(err) => {
                self.notice = Some((
                    "scheme_dict_mgr",
                    tr_args("dictionaries.scheme_dicts_failed", &[("error", &err)]),
                ));
            }
        }
    }

    pub(super) fn write_yong_sample_scheme_toml(&mut self) {
        let Some((id, dir)) = self.active_scheme_dir() else {
            return;
        };
        let toml_dir = crate::system::paths::user_dirs()
            .map(|dirs| dirs.scheme_override_toml_dir(&id, &dir))
            .unwrap_or(dir);
        match yima_platform::scheme_dict_cache::rime_tree::write_yong_sample_scheme_toml(
            &toml_dir, &id,
        ) {
            Ok(path) => {
                let p = path.display().to_string();
                self.notice = Some((
                    "scheme_dict_mgr",
                    tr_args("dictionaries.scheme_dicts_sample_ok", &[("path", &p)]),
                ));
            }
            Err(err) => {
                self.notice = Some((
                    "scheme_dict_mgr",
                    tr_args("dictionaries.scheme_dicts_failed", &[("error", &err)]),
                ));
            }
        }
    }

    pub(super) fn deploy_all_binaries(&mut self) {
        let Some(dirs) = crate::system::paths::user_dirs() else {
            self.notice = Some(("deploy", tr("common.no_data_dir").to_owned()));
            return;
        };
        match yima_platform::deploy::deploy_all(&dirs, &self.config) {
            Ok(summary) => {
                let _ = yima_platform::deploy::send_reload_binaries();
                self.dirty_deploy =
                    yima_platform::deploy::check_dirty_for(&dirs, &self.config).dirty_items;
                self.refresh_scheme_dict_plan();
                self.library = Library::scan_for(&self.config);
                self.notice = Some((
                    "deploy",
                    tr_args(
                        "common.deploy_done",
                        &[
                            ("schemes", &summary.compiled_schemes),
                            ("symbols", &summary.compiled_symbols),
                            ("tips", &summary.compiled_tips),
                            ("entries", &summary.total_entries),
                        ],
                    ),
                ));
            }
            Err(err) => {
                self.notice = Some(("deploy", tr_args("common.deploy_failed", &[("error", &err)])));
            }
        }
    }

    /// 导出系统/用户造词时默认带方案名称（与 `.dict.yaml` 兼容）。
    /// 形码词库只写入明确启用的方案，不替用户选一个默认目标。
    pub(crate) fn code_target(&self) -> Option<CodeTarget> {
        let id = self.config.general.code()?;
        let scheme = self
            .library
            .code_schemes
            .iter()
            .find(|scheme| scheme.id == id)?;
        Some(CodeTarget {
            label: scheme.label.clone(),
            id,
        })
    }

    /// 导入完了：之前关掉过的同名词库重新打开（码表改成用刚导入的那张），重扫清单，把结果显示出来。
    pub(super) fn imported(&mut self, report: Report) {
        let kind = report.kind;
        let (section, key) = kind.disabled_key();
        let disabled = match kind {
            Kind::Dictionary | Kind::CodeWords => &self.config.dictionaries.disabled,
            Kind::CodeTable => &self.config.aux_code.disabled,
        };
        let kept: Vec<String> = disabled
            .iter()
            .filter(|stem| !report.imported.contains(stem))
            .cloned()
            .collect();
        if kept.len() != disabled.len() {
            self.write_list(section, key, &kept);
        }
        if kind == Kind::CodeTable
            && let Some(stem) = report.imported.last()
        {
            self.write("aux_code", "scheme", stem.as_str());
        }
        self.library = Library::scan_for(&self.config);
        self.notify_server_reload();
        self.notice = Some((kind.slot(), report.lines.join("\n")));
    }

    /// 把「我的词库」里的一本导出成 TSV：选存到哪，后台写出，结果显示在词库那一组下面。
    pub(super) fn export_dict(&mut self, stem: &str) {
        let started = self
            .export
            .start(stem.to_owned(), self.window.clone(), self.waker.clone());
        #[cfg(not(windows))]
        if started {
            self.notice = Some((Kind::Dictionary.slot(), tr("library.exporting").to_owned()));
        }
        #[cfg(windows)]
        let _ = started;
    }

    /// 升级后要补下的词库全部排进下载队列（已经在下、在排的不重复加）。词库清单到手时调；
    /// 失败的这次不重试，下次打开设置再排。
    pub(super) fn restore_next(&mut self) {
        let index = self.dict_index.state().items;
        for entry in self.restore.pending(&self.config, &self.library, &index) {
            if self
                .download
                .stage_of(&Item::Dict(entry.id.clone()))
                .is_some()
            {
                continue;
            }
            tracing::info!(id = entry.id, "restoring dictionary after upgrade");
            if let Err(error) = self
                .download
                .start(entry.target(), notify(self.waker.clone()))
            {
                tracing::warn!(id = entry.id, %error, "restore download not started");
            }
        }
    }
}
