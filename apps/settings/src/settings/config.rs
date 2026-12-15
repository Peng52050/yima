//! 写配置文件：原地改一项再重读，输入法热加载它。

use yima_download::OfflineModelInstall;
use yima_platform::{Config, LocalModel};

use crate::jobs::model_index::ModelEntry;

use super::Settings;

impl Settings {
    pub(super) fn write(&mut self, section: &str, key: &str, value: impl Into<toml_edit::Value>) {
        self.write_many([(section, key, value.into())]);
    }

    /// 相关参数一次持久化，避免输入法看到半套变更，或每改一项就同步重刷设置。
    pub(super) fn write_many<'a>(
        &mut self,
        edits: impl IntoIterator<Item = (&'a str, &'a str, toml_edit::Value)>,
    ) -> bool {
        match Config::edit_and_load(&self.path, edits) {
            Ok(config) => {
                self.apply_loaded_config(config);
                true
            }
            Err(error) => {
                // 解析诊断可能附带配置片段；对日志只写失败类型，不回显设置值。
                tracing::error!("Settings transaction failed");
                self.config_error = Some(error.to_string());
                false
            }
        }
    }

    /// 兼容旧配置：如果 `[general] font` 还有非空全局字体，把它迁到当前主题名下并清空全局项，
    /// 避免切去新主题或导入带字体主题时把旧全局字体串过去。
    pub(super) fn migrate_legacy_font(&mut self) {
        let legacy = self.config.general.font.trim().to_owned();
        if legacy.is_empty() {
            return;
        }
        let theme_id = self.config.general.theme_id().to_owned();
        let mut edits = vec![("general", "font", "".into())];
        if !self.config.theme_fonts.contains_key(&theme_id) {
            edits.push(("theme_fonts", theme_id.as_str(), legacy.into()));
        }
        self.write_many(edits);
    }

    /// 记住当前主题的自定义字体（空串为「跟随主题」）。
    pub(super) fn set_theme_font(&mut self, font: String) {
        let theme_id = self.config.general.theme_id().to_owned();
        let mut edits = vec![("theme_fonts", theme_id.as_str(), font.into())];
        if !self.config.general.font.trim().is_empty() {
            edits.push(("general", "font", "".into()));
        }
        self.write_many(edits);
    }

    /// 开清单里的一个模型（写 `name`，知意再写用哪一版，最后打开 `enabled`），`None` 是关掉、不用模型（选的留着）。
    pub(super) fn use_model(&mut self, entry: Option<&ModelEntry>) {
        let model = entry.and_then(|entry| Some((entry, entry.engine.local_model()?)));
        let mut edits = vec![("model", "enabled", model.is_some().into())];
        if let Some((entry, model)) = model {
            edits.push(("model", "name", model.key().into()));
            if model == LocalModel::Zhiyi {
                edits.push(("model", "zhiyi_model", entry.id.as_str().into()));
            }
        }
        self.write_many(edits);
    }

    /// 清单里的这个模型是不是正开着。
    pub fn model_on(&self, entry: &ModelEntry) -> bool {
        let model = &self.config.model;
        model.enabled
            && entry.engine.local_model() == Some(model.name)
            && (model.name != LocalModel::Zhiyi || model.zhiyi_model == entry.id)
    }

    /// 离线导入模型完成后自动启用（在模型清单里的走 `use_model`，自定义目录按目录文件识别）。
    pub(super) fn use_offline_model(&mut self, installed: &OfflineModelInstall) {
        if let Some(entry) = self.model_index.entry(&installed.model_id) {
            self.use_model(Some(&entry));
            return;
        }
        let dir = &installed.install_dir;
        if dir.join("model.safetensors").is_file() || dir.join("laya.int8g.onnx").is_file() {
            self.write_many([
                ("model", "name", LocalModel::Zhiyi.key().into()),
                ("model", "zhiyi_model", installed.model_id.as_str().into()),
                ("model", "enabled", true.into()),
            ]);
        } else {
            self.write_many([
                ("model", "name", LocalModel::Tongbian.key().into()),
                ("model", "enabled", true.into()),
            ]);
        }
    }

    pub(super) fn write_list(&mut self, section: &str, key: &str, values: &[String]) {
        let mut array = toml_edit::Array::new();
        for value in values {
            array.push(value.as_str());
        }
        self.write(section, key, array);
    }

    pub(super) fn reload(&mut self) {
        match Config::load(&self.path) {
            Ok(config) => self.apply_loaded_config(config),
            Err(error) => {
                tracing::error!("Could not reload settings");
                self.config_error = Some(error.to_string());
            }
        }
    }

    pub(super) fn apply_loaded_config(&mut self, config: Config) {
        if self.config.model.ollama_host != config.model.ollama_host
            || self.config.model.ollama_model != config.model.ollama_model
            || self.config.model.ollama_dir != config.model.ollama_dir
        {
            self.ollama.cancel();
        }
        if self.cloud_test.running() && self.config.predict != config.predict {
            self.cloud_test.cancel();
            self.notice = Some(("cloud", crate::i18n::tr("cloud_test.cancelled").to_owned()));
        }
        if self.config.download != config.download {
            self.download.set_config(config.download.clone());
        }
        if self.config.spelling_rules.rules != config.spelling_rules.rules {
            self.spelling_editor.sync(
                super::spelling::SpellingKind::Correction,
                &config.spelling_rules.rules,
            );
        }
        if self.config.tolerant_spelling_rules.rules != config.tolerant_spelling_rules.rules {
            self.tolerant_spelling_editor.sync(
                super::spelling::SpellingKind::Tolerant,
                &config.tolerant_spelling_rules.rules,
            );
        }
        self.config = config;
        self.config_error = None;
    }
}
