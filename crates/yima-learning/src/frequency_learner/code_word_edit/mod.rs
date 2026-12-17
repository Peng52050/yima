//! 仅对来源明确的形码用户词做精确删除和撤销。

use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;

use yima_core::storage::write_atomic_strict;

use super::FrequencyLearner;
use super::code_words::CodeWords;
use crate::LearningError;

/// 一个具备明确来源、方案、词条与全码的编辑凭据。仅用于创建它的词表及其当时代次。
///
/// 调用方必须另行核对当前候选的来源、会话、焦点和私密状态，不得以候选文字反推目标。
pub struct CodeWordEdit {
    key: (String, String),

    code: String,

    revision: Arc<()>,

    /// 删除后仅在已写出的字节仍原样存在时撤销，避免覆盖外部更新。
    restore: Option<(String, String)>,
}

impl FrequencyLearner {
    /// 给已识别为个人形码词的精确记录创建删除凭据。
    pub fn code_word_deletion(&self, scheme: &str, text: &str, code: &str) -> Option<CodeWordEdit> {
        let key = (scheme.to_owned(), text.to_owned());
        if self.path.is_none()
            || self.code_words.words.get(&key)? != code
            || self.code_words.dirty
            || self.code_words.ambiguous.contains(&key)
        {
            return None;
        }
        Some(CodeWordEdit {
            key,
            code: code.to_owned(),
            revision: self.code_words.revision.clone(),
            restore: None,
        })
    }

    /// 删除一个已落盘的确切形码用户词，或执行其撤销。删除成功返回一次性撤销凭据。
    /// 文件无法安全改写、已被手动编辑或数据未落盘时拒绝操作，不改词频及其他数据。
    pub fn apply_code_word_edit(
        &mut self,
        edit: &CodeWordEdit,
    ) -> Result<Option<CodeWordEdit>, LearningError> {
        if self.code_words.dirty || !Arc::ptr_eq(&self.code_words.revision, &edit.revision) {
            return Err(io::Error::other("stale user code word edit").into());
        }
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| io::Error::other("user code words have no persistent store"))?
            .with_file_name("user-code-words.tsv");

        let current = read_regular(&path)?;
        if let Some((previous, expected)) = &edit.restore {
            if current != *expected || self.code_words.words.contains_key(&edit.key) {
                return Err(io::Error::other("user code words changed before undo").into());
            }
            replace(&path, &current, previous)?;
            if let Some(dir) = path.parent() {
                let yaml_path = yima_core::user_words_yaml_path(dir, Some(&edit.key.0));
                if yaml_path.is_file() {
                    let _ = yima_core::append_user_word_yaml(&yaml_path, &edit.key.1, &edit.code);
                }
            }
            self.code_words.learn(&edit.key.0, &edit.key.1, &edit.code);
            self.code_words.dirty = false;
            Ok(None)
        } else {
            let mut disk = CodeWords::default();
            if disk.load(&current) != 0 || disk.words != self.code_words.words {
                return Err(io::Error::other("user code words changed on disk").into());
            }

            let target = format!("{}\t{}\t{}", edit.key.0, edit.key.1, edit.code);
            let mut scoped_matches = 0;
            let mut exact_matches = 0;
            let shortened: String = current
                .split_inclusive('\n')
                .filter(|line| {
                    let trimmed = line.trim();
                    let mut columns = trimmed.split('\t');
                    if columns.next() == Some(edit.key.0.as_str())
                        && columns.next() == Some(edit.key.1.as_str())
                    {
                        scoped_matches += 1;
                    }
                    if trimmed == target {
                        exact_matches += 1;
                        false
                    } else {
                        true
                    }
                })
                .collect();
            if exact_matches != 1 || scoped_matches != 1 {
                return Err(io::Error::other("user code word is missing or ambiguous").into());
            }

            replace(&path, &current, &shortened)?;
            if let Some(dir) = path.parent() {
                let yaml_path = yima_core::user_words_yaml_path(dir, Some(&edit.key.0));
                if yaml_path.is_file() {
                    let _ = yima_core::remove_user_code_word_yaml(&yaml_path, &edit.key.1, &edit.code);
                }
            }
            self.code_words.remove_record(&edit.key);
            Ok(Some(CodeWordEdit {
                key: edit.key.clone(),
                code: edit.code.clone(),
                revision: self.code_words.revision.clone(),
                restore: Some((current, shortened)),
            }))
        }
    }
}

fn read_regular(path: &Path) -> io::Result<String> {
    if !path.symlink_metadata()?.file_type().is_file() {
        return Err(io::Error::other(
            "user code word store is not a regular file",
        ));
    }
    std::fs::read_to_string(path)
}

fn replace(path: &Path, expected: &str, text: &str) -> io::Result<()> {
    let permissions = path.symlink_metadata()?.permissions();
    if permissions.readonly() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "user code word store is read-only",
        ));
    }
    write_atomic_strict(path, |output| {
        output.get_ref().set_permissions(permissions)?;
        output.write_all(text.as_bytes())?;
        if read_regular(path)? != expected {
            return Err(io::Error::other("user code words changed during edit"));
        }
        Ok(())
    })
}
