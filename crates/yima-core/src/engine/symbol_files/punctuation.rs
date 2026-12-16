//! 只读后台检查公用全半角标点文件；无效内容不替换当前规则。

use std::io::{self, Read};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::punctuation::{MAX_RIME_PUNCTUATION_BYTES, RimePunctuation};

use super::{PUNCTUATION_YAML, SYMBOLS_SHARED_DIR, check_type, open};

#[derive(Clone, Default)]
pub struct SharedPunctuationWatcher {
    observed: Option<[u8; 32]>,
    read_error: Option<io::ErrorKind>,
}

impl SharedPunctuationWatcher {
    /// 内容变更时返回一个已解析的覆盖层。源文件删掉时返回空表；
    /// 临时读错或解析失败时不返回覆盖层，保留运行中的上一版。
    pub fn refresh(&mut self, schemes: &Path) -> io::Result<Option<RimePunctuation>> {
        let dir = schemes.join(SYMBOLS_SHARED_DIR);
        let src = dir.join(PUNCTUATION_YAML);
        let raw = match check_type(schemes, true)
            .and_then(|_| check_type(&dir, true))
            .and_then(|_| check_type(&src, false))
            .and_then(|_| read_source(&src))
        {
            Ok(raw) => {
                self.read_error = None;
                raw
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.read_error = None;
                return Ok(self.observed.take().map(|_| RimePunctuation::default()));
            }
            Err(error) => {
                return if self.read_error.replace(error.kind()) == Some(error.kind()) {
                    Ok(None)
                } else {
                    Err(error)
                };
            }
        };
        let digest = Sha256::digest(&raw).into();
        if self.observed.replace(digest) == Some(digest) {
            return Ok(None);
        }
        let text =
            std::str::from_utf8(&raw).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let table = RimePunctuation::parse_live_file(text)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        Ok(Some(table))
    }
}

fn read_source(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open(path)?
        .take((MAX_RIME_PUNCTUATION_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_RIME_PUNCTUATION_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "punctuation file too large",
        ));
    }
    Ok(bytes)
}
