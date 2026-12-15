//! 资源自动发现时优先统一扩展名，仍接受锁定发布包中的旧名称。

use std::io::Read;
use std::path::{Path, PathBuf};

use zerocopy::FromBytes;

use crate::{
    Container, DICT_EXTENSION, EXTENSION, Header, Kind, LEGACY_MODEL_EXTENSION, MODEL_EXTENSION,
    is_dict_ext, is_model_ext, is_valid_magic,
};

/// 查找自动定位的资源文件；同一主干优先新扩展名，找不到才用旧扩展名。
/// 不用于用户明确选择的文件。非容器扩展名按原路径查找。
pub fn find_compatible_file(path: &Path) -> Option<PathBuf> {
    let ext = path.extension().and_then(|ext| ext.to_str());
    let choices = if ext.is_some_and(is_dict_ext) {
        [DICT_EXTENSION, EXTENSION]
    } else if ext.is_some_and(is_model_ext) {
        [MODEL_EXTENSION, LEGACY_MODEL_EXTENSION]
    } else {
        return path.is_file().then(|| path.to_owned());
    };
    let preferred = path.with_extension(choices[0]);
    let legacy = path.with_extension(choices[1]);
    // 两个版本并存时不让明显损坏的新副本挡住旧资源。没有旧副本时，上层仍拿到新路径并报告具体的加载错误。
    if preferred.is_file()
        && (!legacy.is_file()
            || container_kind(&preferred).is_some_and(|kind| {
                container_kind(&legacy).is_none_or(|old_kind| old_kind == kind)
                    && Container::open(&preferred, kind).is_ok()
            }))
    {
        Some(preferred)
    } else if legacy.is_file() {
        Some(legacy)
    } else {
        path.is_file().then(|| path.to_owned())
    }
}

fn container_kind(path: &Path) -> Option<Kind> {
    let mut header = [0; Header::SIZE];
    std::fs::File::open(path)
        .ok()?
        .read_exact(&mut header)
        .ok()?;
    let header = Header::read_from_bytes(&header).ok()?;
    is_valid_magic(&header.magic)
        .then(|| Kind::from_code(header.kind))
        .flatten()
}
