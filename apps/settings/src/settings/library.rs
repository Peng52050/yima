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
        self.library = Library::scan();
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
