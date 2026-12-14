//! 简码导入只替换用户确认的当前方案。源表和上一次源表保存在用户目录。
use super::Settings;
use yima_core::ShortcodeTable;

impl Settings {
    pub(super) fn import_shortcodes(&mut self) {
        let scope = self.config.shortcode_scope();
        if !ShortcodeTable::valid_scope(&scope) {
            self.notice = Some(("shortcodes", "请先选择有效方案。".to_owned()));
            return;
        }
        let Some(src) = self
            .file_dialog()
            .set_title(format!("导入当前方案简码 · {scope}"))
            .add_filter(
                "简码表",
                &["txt", "tsv", "yaml", "yml", "source", "previous"],
            )
            .pick_file()
        else {
            return;
        };
        let Some(user) = crate::system::paths::user_dir() else {
            self.notice = Some(("shortcodes", crate::i18n::tr("common.no_data_dir").to_owned()));
            return;
        };
        let root = user.join("schemes");
        let result = (|| -> Result<Option<usize>, String> {
            if src.metadata().map_err(|e| e.to_string())?.len() > 16 * 1024 * 1024 {
                return Err("简码文件超过 16 MiB".into());
            }
            let text = std::fs::read_to_string(&src).map_err(|e| e.to_string())?;
            let parsed = ShortcodeTable::parse_text(&text);
            if parsed.is_empty() {
                return Err("没有找到有效简码，请检查编码与词条列。".into());
            }
            let target = root.join(&scope);
            let preview = parsed.preview(3);
            let note = format!(
                "当前方案  {scope}\n有效简码  {} 条（去重后）\n{}\n\n替换该方案的简码，其他方案不变。上次导入的源表保留为 shortcodes.previous。\n保存至 {}",
                parsed.len(),
                preview,
                target.display()
            );
            if rfd::MessageDialog::new()
                .set_title("确认导入当前方案简码")
                .set_description(note)
                .set_buttons(rfd::MessageButtons::OkCancel)
                .show()
                != rfd::MessageDialogResult::Ok
            {
                return Ok(None);
            }
            let current = yima_platform::Config::load(&self.path).map_err(|e| e.to_string())?;
            if scope != current.shortcode_scope() {
                return Err("方案已切换，已取消本次导入。".into());
            }
            ShortcodeTable::import_for_scheme(&root, &scope, &text)
                .map(Some)
                .map_err(|e| e.to_string())
        })();
        self.notice = match result {
            Ok(Some(n)) => Some(("shortcodes", format!("{scope} 已导入 {n} 条简码。"))),
            Ok(None) => None,
            Err(e) => Some(("shortcodes", e)),
        };
    }
}
