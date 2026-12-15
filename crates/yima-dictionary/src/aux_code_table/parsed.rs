//! Rime 码表文本的解析：列位置、跨文件合表与导入统计。

use std::path::Path;

use super::columns::{Columns, default_column_names, names_to_columns};
use super::table::is_valid_code;

/// 一份码表文件（不含 `import_tables` 合进来的部分）解析出来的东西。
#[derive(Debug, Default)]
pub(super) struct ParsedTable {
    /// YAML 头里的 `name:`。
    pub name: Option<String>,

    /// YAML 头里的 `version:`。
    pub version: Option<String>,

    /// 要一并读入的其他码表（`import_tables` 的原样字符串，相对路径由调用方按主文件目录解析）。
    pub import_tables: Vec<String>,

    /// 列位置。
    pub columns: Columns,

    /// `(词, 码)` 对，码已经过校验。
    pub pairs: Vec<(String, String)>,

    /// 正文行数（不含注释与空行）。
    pub read: usize,

    /// 成功建成条目的行数。
    pub with_code: usize,

    /// 有词没有码的行数。
    pub no_code: usize,

    /// 码非法被丢掉的行数。
    pub skipped: usize,
}

impl ParsedTable {
    /// 解析一份码表文本：`---` … `...` 是 YAML 头（`name` / `version` / `columns` / `import_tables`），
    /// 正文每行按 `columns` 的列位置取词与码。没有头、直接 `词\t码` 的纯文本也认（按缺省列序）。
    pub fn parse(text: &str) -> Self {
        let mut parsed = Self::default();
        let mut names: Vec<String> = default_column_names();
        let mut in_header = false;
        let mut header_done = false;
        let mut pending_imports = false;
        let mut pending_columns = false;
        let mut parsed_columns: Vec<String> = Vec::new();
        let mut body: Vec<&str> = Vec::new();
        for raw in text.lines() {
            let line = raw.trim_end();
            let trimmed = line.trim();
            if !header_done {
                if trimmed == "---" {
                    in_header = true;
                    continue;
                }
                if trimmed == "..." {
                    header_done = true;
                    pending_imports = false;
                    pending_columns = false;
                    continue;
                }
                // 还没显式进 `---` 头：开头的空行与 `#` 注释行先跳过——
                // 首行是注释 / 空行会把下面的启发式永久置位，整份正文都被当头吞掉
                if !in_header && (trimmed.is_empty() || trimmed.starts_with('#')) {
                    continue;
                }
                // 无显式分隔符时只识别已知元数据，不让一条坏正文把后续有效行吞进头部。
                let implicit_header = !line.contains('\t')
                    && split_key(trimmed).is_some_and(|(key, _)| {
                        matches!(key, "name" | "version" | "columns" | "import_tables")
                    });
                if in_header || implicit_header {
                    in_header = true;
                    if trimmed.is_empty() || trimmed.starts_with('#') {
                        continue;
                    }
                    if pending_imports {
                        match trimmed.strip_prefix("- ") {
                            Some(item) => {
                                push_import(&mut parsed, item);
                                continue;
                            }
                            None => pending_imports = false,
                        }
                    }
                    if pending_columns {
                        match trimmed.strip_prefix("- ") {
                            Some(item) => {
                                let item = strip_inline_comment(item);
                                if !item.is_empty() {
                                    parsed_columns.push(unquote(item));
                                }
                                continue;
                            }
                            None => pending_columns = false,
                        }
                    }
                    if let Some((key, value)) = split_key(trimmed) {
                        let value = strip_inline_comment(value);
                        match key {
                            "name" => parsed.name = Some(unquote(value)),
                            "version" => parsed.version = Some(unquote(value)),
                            "columns" => {
                                if value.is_empty() {
                                    pending_columns = true;
                                    parsed_columns.clear();
                                } else {
                                    names = inline_list(value).unwrap_or_else(|| {
                                        value.split_whitespace().map(str::to_owned).collect()
                                    });
                                }
                            }
                            "import_tables" => match inline_list(value) {
                                Some(items) => parsed.import_tables.extend(items),
                                None => pending_imports = true,
                            },
                            _ => {}
                        }
                    }
                    continue;
                }
                header_done = true;
            }
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            body.push(line);
        }
        if !parsed_columns.is_empty() {
            names = parsed_columns;
        }
        parsed.columns = names_to_columns(&names);
        for line in body {
            parsed.push_body(line);
        }
        parsed
    }

    /// 正文一行：按列下标取词与码。码列里空格分开的多个码都收（Rime 的简码 / 全码写法）。
    fn push_body(&mut self, line: &str) {
        self.read += 1;
        let fields: Vec<&str> = line.split('\t').map(str::trim).collect();
        let Some(word) = fields
            .get(self.columns.text)
            .copied()
            .filter(|word| !word.is_empty())
        else {
            self.skipped += 1;
            return;
        };
        let Some(code_index) = self.columns.code else {
            self.no_code += 1;
            return;
        };
        let field = fields.get(code_index).copied().unwrap_or_default();
        let mut produced = 0;
        // 兼容万象 / 自定义直接辅码格式：`a;ui` / `a/ui`（单字）与 `a;ui ba;ae` / `a/ui ba/ae`（词组，取分隔符后的辅码）
        if field
            .split_whitespace()
            .any(|token| legacy_aux_code(token).is_some())
        {
            let aux_parts: Vec<&str> = field
                .split_whitespace()
                .filter_map(legacy_aux_code)
                .collect();
            if word.chars().count() == 1 {
                for aux in aux_parts {
                    let code = aux.to_ascii_lowercase();
                    if is_valid_code(&code) {
                        self.pairs.push((word.to_owned(), code));
                        produced += 1;
                    }
                }
            } else if aux_parts.len() == word.chars().count() {
                // 词组行按每字首辅码拼成词码（与常规四码/双辅码词规则对齐）
                let joined: String = aux_parts
                    .iter()
                    .filter_map(|a| a.chars().next())
                    .collect::<String>()
                    .to_ascii_lowercase();
                if is_valid_code(&joined) {
                    self.pairs.push((word.to_owned(), joined));
                    produced += 1;
                }
            }
        } else {
            for token in field.split_whitespace() {
                let code = token.to_ascii_lowercase();
                if is_valid_code(&code) {
                    self.pairs.push((word.to_owned(), code));
                    produced += 1;
                }
            }
        }
        if produced > 0 {
            self.with_code += 1;
        } else if field.is_empty() {
            self.no_code += 1;
        } else {
            self.skipped += 1;
        }
    }
}

fn legacy_aux_code(token: &str) -> Option<&str> {
    let (pinyin, code) = token.split_once([';', '/'])?;
    let pinyin = pinyin.trim_end_matches(['1', '2', '3', '4', '5']);
    (!pinyin.is_empty() && pinyin.bytes().all(|b| b.is_ascii_alphabetic()) && !code.is_empty())
        .then_some(code)
}

/// 剥离 YAML 行尾 `# ...` 注释（不影响引号内内容）。
fn strip_inline_comment(s: &str) -> &str {
    let s = s.trim();
    if s.starts_with('"') || s.starts_with('\'') {
        return s;
    }
    s.split('#').next().unwrap_or("").trim()
}

/// 追加一条 `import_tables`。
fn push_import(parsed: &mut ParsedTable, item: &str) {
    let item = unquote(strip_inline_comment(item));
    if !item.is_empty() {
        parsed.import_tables.push(item);
    }
}

/// `key: value` 拆成两半；不是这个形状返回 `None`。
fn split_key(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once(':')?;
    let key = key.trim();
    (!key.is_empty() && !key.contains(char::is_whitespace)).then_some((key, value.trim()))
}

/// `[a, b]` 形式的行内列表；不是这个形状返回 `None`。
fn inline_list(value: &str) -> Option<Vec<String>> {
    let body = value.strip_prefix('[')?.strip_suffix(']')?;
    Some(
        body.split(',')
            .map(|item| unquote(item.trim()))
            .filter(|item| !item.is_empty())
            .collect(),
    )
}

/// 去掉 YAML 值两边的引号。
fn unquote(value: &str) -> String {
    value.trim().trim_matches(['\'', '"']).to_owned()
}

/// 码表文件的主干名：`stroke.dict.yaml` → `stroke`（与词库导入同一套规则）。
pub(super) fn stem_of(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let stem = crate::import::strip_extensions(name);
    (!stem.is_empty()).then_some(stem)
}
