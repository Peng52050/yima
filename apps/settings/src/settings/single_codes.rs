use std::fs::{self, OpenOptions};
use std::io::Write;

use rfd::{MessageButtons, MessageDialog, MessageDialogResult};
use yima_platform::{Config, code_schemes::SingleTable};

use crate::i18n::{tr, tr_args};

use super::Settings;

#[derive(Debug, Clone, Copy)]
pub enum SingleCodesAction {
    Replace,
    Export,
    Restore,
}

impl Settings {
    pub(super) fn manage_single_codes(
        &mut self,
        id: &str,
        variant: SingleTable,
        action: SingleCodesAction,
    ) {
        let result = (|| -> Result<Option<String>, String> {
            let root = crate::system::paths::user_dirs()
                .ok_or_else(|| tr("common.no_data_dir").to_owned())?
                .custom();
            let Some(entry) = self
                .library
                .code_schemes
                .iter()
                .find(|entry| entry.id == id && variant.available(entry))
            else {
                return Err(tr("single_codes.changed").to_owned());
            };
            let verify_target = || {
                let current = Config::load(&self.path).map_err(|e| e.to_string())?;
                if current.general.code().as_deref() != Some(id) {
                    Err(tr("single_codes.changed").to_owned())
                } else {
                    Ok(())
                }
            };
            verify_target()?;
            let factory = variant.factory_path(entry).expect("available");
            let name = format!(
                "{} · {}",
                entry.label,
                match (id, variant) {
                    ("yima_yi", SingleTable::Primary) => tr("single_codes.grand_42"),
                    (_, SingleTable::Fixed3) => tr("single_codes.grand_fixed3"),
                    _ => tr("single_codes.title"),
                }
            );
            match action {
                SingleCodesAction::Replace => {
                    let Some(path) = self
                        .file_dialog()
                        .set_title(tr("single_codes.replace"))
                        .add_filter(tr("single_codes.title"), &["txt", "tsv"])
                        .pick_file()
                    else {
                        return Ok(None);
                    };
                    let (text, count) = variant.preview(id, &path).map_err(|e| e.to_string())?;
                    let note = tr_args(
                        "single_codes.confirm_replace",
                        &[("name", &name), ("count", &count)],
                    );
                    if !confirm(tr("single_codes.replace"), &note) {
                        return Ok(None);
                    }
                    verify_target()?;
                    variant
                        .install(&root, id, &text)
                        .map_err(|e| e.to_string())?;
                    Ok(Some(tr("single_codes.replaced").to_owned()))
                }
                SingleCodesAction::Export => {
                    let Some(path) = self
                        .file_dialog()
                        .set_title(tr("single_codes.export"))
                        .set_file_name(format!("{id}-{variant:?}.tsv"))
                        .add_filter("TSV", &["tsv"])
                        .save_file()
                    else {
                        return Ok(None);
                    };
                    let source = variant.override_path(entry).unwrap_or(factory);
                    let (text, _) = variant.preview(id, source).map_err(|e| e.to_string())?;
                    let result = OpenOptions::new().write(true).create_new(true).open(&path);
                    let mut file = result.map_err(|e| e.to_string())?;
                    if let Err(error) = file
                        .write_all(text.as_bytes())
                        .and_then(|_| file.sync_all())
                    {
                        drop(file);
                        let _ = fs::remove_file(&path);
                        return Err(error.to_string());
                    }
                    Ok(Some(tr("single_codes.exported").to_owned()))
                }
                SingleCodesAction::Restore => {
                    if variant.override_path(entry).is_none() {
                        return Ok(Some(tr("single_codes.factory").to_owned()));
                    }
                    let note = tr_args("single_codes.confirm_restore", &[("name", &name)]);
                    if !confirm(tr("single_codes.restore"), &note) {
                        return Ok(None);
                    }
                    verify_target()?;
                    variant
                        .restore_factory(&root, id)
                        .map_err(|e| e.to_string())?;
                    Ok(Some(tr("single_codes.restored").to_owned()))
                }
            }
        })();
        if let Ok(Some(text)) | Err(text) = result {
            self.library.rescan_schemes_for(&self.config);
            self.notice = Some(("single_codes", text));
        }
    }
}

fn confirm(title: &str, message: &str) -> bool {
    MessageDialog::new()
        .set_title(title)
        .set_description(message)
        .set_buttons(MessageButtons::OkCancel)
        .show()
        == MessageDialogResult::Ok
}
