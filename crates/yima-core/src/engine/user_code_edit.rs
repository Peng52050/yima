//! 形码用户词的显式精确删除：只接受当前纯形码缓冲里已打全且来源唯一的候选。

use std::any::Any;

use crate::candidate::{Candidate, CandidateKind};
use crate::traditional::TraditionalVariant;

use super::{Engine, Learner};

/// 学习器持有真实的记录代次；平台只持有撤销凭据，不读写词库。
pub struct CodeWordUndo {
    text: String,

    code: String,

    scheme: String,

    record: Box<dyn Any + Send>,
}

impl CodeWordUndo {
    pub fn removed_notice(&self) -> String {
        crate::i18n::tr_args(
            "code_word_edit.removed",
            &[("text", &self.text), ("code", &self.code)],
        )
    }

    pub fn restored_notice(&self) -> String {
        crate::i18n::tr_args(
            "code_word_edit.restored",
            &[("text", &self.text), ("code", &self.code)],
        )
    }

    pub fn remove_failed_notice() -> String {
        crate::i18n::tr("code_word_edit.remove_failed").to_owned()
    }

    pub fn restore_failed_notice() -> String {
        crate::i18n::tr("code_word_edit.restore_failed").to_owned()
    }
}

impl Engine {
    fn exact_word_scope(&self) -> Option<&str> {
        let composition = self.composition();
        (!self.is_private()
            && !self.english_mode()
            && self.code_only()
            && self.traditional() == TraditionalVariant::Off
            && !self.in_aux()
            && !self.raw_mode()
            && !self.question_mode()
            && !self.expression_mode()
            && composition.cursor() == composition.text().len()
            && composition.scope() == composition.text()
            && !composition.scope().is_empty()
            && composition
                .scope()
                .bytes()
                .all(|byte| byte.is_ascii_lowercase()))
        .then_some(composition.scope())
    }

    /// 仅按已显示的候选与实际码表重新核实来源；不从显示辅码或词文本猜测。
    pub fn can_remove_exact_user_code_word(&self, candidate: &Candidate) -> bool {
        const MAX_PROBE: usize = 512;
        if candidate.kind != CandidateKind::Code {
            return false;
        }
        let Some(scope) = self.exact_word_scope() else {
            return false;
        };
        let Some(scheme) = self.code.as_ref() else {
            return false;
        };
        if self.shortcodes.contains(scope, &candidate.text) {
            return false;
        }
        let built_in = scheme.table.lookup(scope, MAX_PROBE);
        if built_in.len() == MAX_PROBE || built_in.iter().any(|hit| hit.text == candidate.text) {
            // 静态词和用户词一旦合并就不能靠可见文本区分；探测未覆盖时也拒绝。
            return false;
        }
        let Some(words) = self.learner.user_code_words(&scheme.key) else {
            return false;
        };
        let hits = words.lookup(scope, MAX_PROBE);
        hits.len() < MAX_PROBE
            && hits
                .iter()
                .filter(|hit| hit.text == candidate.text)
                .map(|hit| (hit.exact, hit.pinyin))
                .eq([(true, scope)])
    }

    /// 失败不回退为按词面全局遗忘。没有可安全编辑的记录时不处理按键。
    pub fn remove_exact_user_code_word(
        &mut self,
        candidate: &Candidate,
    ) -> std::io::Result<Option<CodeWordUndo>> {
        if !self.can_remove_exact_user_code_word(candidate) {
            return Ok(None);
        }
        let code = self.composition.scope().to_owned();
        let scheme = self.code.as_ref().expect("checked code scheme").key.clone();
        let text = candidate.text.clone();
        let record = self
            .learner
            .inner_mut()
            .remove_user_code_word_exact(&scheme, &text, &code)?;
        if record.is_some()
            && let Some(dir) = &self.user_words_yaml_dir
        {
            let yaml_path = super::user_words_yaml::user_words_yaml_path(dir, Some(&scheme));
            let _ = super::user_words_yaml::remove_user_code_word_yaml(&yaml_path, &text, &code);
        }
        Ok(record.map(|record| CodeWordUndo {
            text,
            code,
            scheme,
            record,
        }))
    }

    pub fn can_restore_exact_user_code_word(&self, undo: &CodeWordUndo) -> bool {
        self.exact_word_scope() == Some(undo.code.as_str())
            && self
                .code
                .as_ref()
                .is_some_and(|scheme| scheme.key == undo.scheme)
    }

    /// 只有同一当前方案与缓冲还能撤销，存储层会进一步拒绝旧记录代次或外部改动。
    pub fn restore_exact_user_code_word(&mut self, undo: &CodeWordUndo) -> std::io::Result<bool> {
        if !self.can_restore_exact_user_code_word(undo) {
            return Ok(false);
        }
        let restored = self
            .learner
            .inner_mut()
            .restore_user_code_word_exact(undo.record.as_ref())?;
        if restored
            && let Some(dir) = &self.user_words_yaml_dir
        {
            let yaml_path =
                super::user_words_yaml::user_words_yaml_path(dir, Some(&undo.scheme));
            let _ = super::user_words_yaml::append_user_word_yaml(
                &yaml_path,
                &undo.text,
                &undo.code,
            );
        }
        Ok(restored)
    }
}
