//! 仅迁移应用创建并拥有的缓存，保留源正文、标志位和元数据的每个字节。

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use zerocopy::FromBytes;

use crate::{
    Container, DICT_EXTENSION, EXTENSION, Header, Kind, LEGACY_MODEL_EXTENSION, MAGIC,
    MODEL_EXTENSION, is_valid_magic,
};

fn rewrite_header_to_stage<E: std::fmt::Display>(
    legacy: &Path,
    staged: &Path,
    kind: Kind,
    validate: &impl Fn(&Path) -> Result<(), E>,
) -> io::Result<()> {
    let mut input = BufReader::new(File::open(legacy)?);
    read_magic(&mut input)?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(staged)?;
    let result = (|| {
        output.write_all(&MAGIC)?;
        io::copy(&mut input, &mut output)?;
        output.sync_all()?;
        drop(output);
        verify(staged, kind, validate)
    })();
    if result.is_err() {
        let _ = fs::remove_file(staged);
    }
    result
}

/// 将应用自己生成的旧缓存复制到调用方的私有暂存目录，仅修改已识别的魔数。
/// 校验旧文件和新文件的容器及业务类型。目标必须不存在；失败时保留原文件。
pub fn copy_owned_cache_to_stage<E: std::fmt::Display>(
    legacy: &Path,
    staged: &Path,
    kind: Kind,
    validate: impl Fn(&Path) -> Result<(), E>,
) -> io::Result<()> {
    check_names(legacy, staged, kind)?;
    if !regular_file(legacy)? {
        return Err(io::Error::from(ErrorKind::NotFound));
    }
    verify(legacy, kind, &validate)?;
    rewrite_header_to_stage(legacy, staged, kind, &validate)
}

/// 读取兼容容器（`.qj` / `.qjm`）时转换为同目录 `.ym` / `.ymm`（`YIMA\0\0\0\0` 魔数），
/// 校验成功后原子替换并删除旧 `.qj` / `.qjm`；若目标只读或转换失败则安全退回原路径读取。
pub fn upgrade_legacy_on_read<E: std::fmt::Display>(
    path: &Path,
    kind: Kind,
    validate: impl Fn(&Path) -> Result<(), E>,
) -> PathBuf {
    let (old_ext, new_ext) = if matches!(kind, Kind::Model | Kind::TrigramModel) {
        (LEGACY_MODEL_EXTENSION, MODEL_EXTENSION)
    } else {
        (EXTENSION, DICT_EXTENSION)
    };
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case(old_ext))
        || !matches!(regular_file(path), Ok(true))
    {
        return path.to_path_buf();
    }
    let target = path.with_extension(new_ext);
    if matches!(regular_file(&target), Ok(true)) && verify(&target, kind, &validate).is_ok() {
        if same_payload(path, &target).unwrap_or(false) {
            let _ = fs::remove_file(path);
        }
        return target;
    }
    if target.exists() || verify(path, kind, &validate).is_err() {
        return path.to_path_buf();
    }
    let staged = path.with_extension(format!("{new_ext}.migrating.{}", std::process::id()));
    let _ = fs::remove_file(&staged);
    if rewrite_header_to_stage(path, &staged, kind, &validate).is_err() {
        let _ = fs::remove_file(&staged);
        return path.to_path_buf();
    }
    match fs::rename(&staged, &target) {
        Ok(()) => {
            let _ = fs::remove_file(path);
            target
        }
        Err(_) => {
            let _ = fs::remove_file(&staged);
            if matches!(regular_file(&target), Ok(true)) && verify(&target, kind, &validate).is_ok() {
                let _ = fs::remove_file(path);
                target
            } else {
                path.to_path_buf()
            }
        }
    }
}

/// 用容器层校验并将 `.qj` / `.qjm` 升级为 `.ym` / `.ymm` 并删除旧文件。
pub fn upgrade_legacy_container(path: &Path, kind: Kind) -> PathBuf {
    upgrade_legacy_on_read(path, kind, |_| Ok::<(), crate::FormatError>(()))
}

/// 按文件头自识别 `Kind` 后升级 `.qj` / `.qjm` 到 `.ym` / `.ymm` 并删除旧文件。
pub fn upgrade_legacy_auto(path: &Path) -> PathBuf {
    let mut header = [0u8; Header::SIZE];
    let ok = File::open(path)
        .and_then(|mut f| f.read_exact(&mut header))
        .is_ok();
    if !ok {
        return path.to_path_buf();
    }
    let Some(header) = Header::read_from_bytes(&header).ok() else {
        return path.to_path_buf();
    };
    if !is_valid_magic(&header.magic) {
        return path.to_path_buf();
    }
    let Some(kind) = Kind::from_code(header.kind) else {
        return path.to_path_buf();
    };
    upgrade_legacy_container(path, kind)
}

/// 只在已原子发布的替代缓存类型合法，而且魔数之外所有字节相同时，才尝试删除同一应用拥有的旧缓存。
/// 不可用于用户词库、外部来源或签名发布数据。映射中的旧缓存不能删除时返回错误，调用方可下次重试。
pub fn remove_replaced_owned_cache<E: std::fmt::Display>(
    legacy: &Path,
    published: &Path,
    kind: Kind,
    validate: impl Fn(&Path) -> Result<(), E>,
) -> io::Result<bool> {
    check_names(legacy, published, kind)?;
    if !regular_file(legacy)? || !regular_file(published)? {
        return Ok(false);
    }
    verify(legacy, kind, &validate)?;
    verify(published, kind, &validate)?;
    #[cfg(unix)]
    File::open(parent(published))?.sync_all()?;
    if !regular_file(legacy)? || !regular_file(published)? || !same_payload(legacy, published)? {
        return Ok(false);
    }
    fs::remove_file(legacy)?;
    Ok(true)
}

/// 与头魔数迁移同样保护旧文件；新容器仅可额外携带一个经调用方认定的缓存分节。
pub fn remove_replaced_owned_cache_with_section<E: std::fmt::Display>(
    legacy: &Path,
    published: &Path,
    kind: Kind,
    extra: [u8; 4],
    validate: impl Fn(&Path) -> Result<(), E>,
) -> io::Result<bool> {
    check_names(legacy, published, kind)?;
    if !regular_file(legacy)? || !regular_file(published)? {
        return Ok(false);
    }
    verify(legacy, kind, &validate)?;
    verify(published, kind, &validate)?;
    #[cfg(unix)]
    File::open(parent(published))?.sync_all()?;
    if !regular_file(legacy)? || !regular_file(published)? {
        return Ok(false);
    }
    let mut destination = BufReader::new(File::open(published)?);
    if read_magic(&mut destination)? != MAGIC {
        return Ok(false);
    }
    let old = Container::open_without_prefetch(legacy, kind).map_err(io::Error::other)?;
    let new = Container::open_without_prefetch(published, kind).map_err(io::Error::other)?;
    let identical = old.matches_with_added_section(&new, extra);
    drop((old, new, destination));
    if !identical {
        return Ok(false);
    }
    fs::remove_file(legacy)?;
    Ok(true)
}

fn check_names(legacy: &Path, target: &Path, kind: Kind) -> io::Result<()> {
    let (old, new) = if matches!(kind, Kind::Model | Kind::TrigramModel) {
        (LEGACY_MODEL_EXTENSION, MODEL_EXTENSION)
    } else {
        (EXTENSION, DICT_EXTENSION)
    };
    if legacy.extension().is_some_and(|ext| ext == old)
        && target.extension().is_some_and(|ext| ext == new)
        && [parent(legacy), parent(target)].into_iter().all(|path| {
            fs::symlink_metadata(path)
                .is_ok_and(|meta| meta.file_type().is_dir() && ordinary(&meta))
        })
    {
        Ok(())
    } else {
        Err(io::Error::new(
            ErrorKind::InvalidInput,
            "not a regular owned cache path",
        ))
    }
}

fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn verify<E: std::fmt::Display>(
    path: &Path,
    kind: Kind,
    validate: &impl Fn(&Path) -> Result<(), E>,
) -> io::Result<()> {
    Container::open(path, kind).map_err(io::Error::other)?;
    validate(path).map_err(|error| io::Error::other(error.to_string()))
}

fn regular_file(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() && ordinary(&meta) => Ok(true),
        Ok(_) => Err(io::Error::new(
            ErrorKind::InvalidInput,
            "not a regular cache file",
        )),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn read_magic(reader: &mut impl Read) -> io::Result<[u8; MAGIC.len()]> {
    let mut magic = [0; MAGIC.len()];
    reader.read_exact(&mut magic)?;
    if !is_valid_magic(&magic) {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "invalid cache magic",
        ));
    }
    Ok(magic)
}

fn same_payload(legacy: &Path, target: &Path) -> io::Result<bool> {
    let mut source = BufReader::new(File::open(legacy)?);
    let mut destination = BufReader::new(File::open(target)?);
    read_magic(&mut source)?;
    if read_magic(&mut destination)? != MAGIC {
        return Ok(false);
    }
    let len = source.get_ref().metadata()?.len();
    if len != destination.get_ref().metadata()?.len() {
        return Ok(false);
    }
    let mut remaining = len.saturating_sub(MAGIC.len() as u64);
    let (mut left, mut right) = ([0; 8192], [0; 8192]);
    while remaining != 0 {
        let n = remaining.min(left.len() as u64) as usize;
        source.read_exact(&mut left[..n])?;
        destination.read_exact(&mut right[..n])?;
        if left[..n] != right[..n] {
            return Ok(false);
        }
        remaining -= n as u64;
    }
    Ok(true)
}

fn ordinary(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 == 0
    }
    #[cfg(not(windows))]
    {
        !metadata.file_type().is_symlink()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MAGIC_LEGACY, Metadata, Writer, find_compatible_file};

    #[test]
    fn owned_migration_preserves_payload_and_refuses_invalid_replacements() {
        let dir = std::env::temp_dir().join(format!("yima-migration-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let stage = dir.join("stage");
        fs::create_dir_all(&stage).unwrap();
        let (old, new, staged) = (
            dir.join("words.qj"),
            dir.join("words.ym"),
            stage.join("words.ym"),
        );
        let external = dir.join("external.qj");
        let mut legacy = Vec::new();
        Writer::new(Kind::Dictionary, &Metadata::default())
            .unwrap()
            .section(*b"TEST", b"record")
            .write(&mut legacy)
            .unwrap();
        legacy[..8].copy_from_slice(&MAGIC_LEGACY);
        fs::write(&old, &legacy).unwrap();
        fs::write(&external, &legacy).unwrap();
        let validate = |path: &Path| -> Result<(), crate::FormatError> {
            let container = Container::open(path, Kind::Dictionary)?;
            if container.bytes(*b"TEST")? == b"record" {
                Ok(())
            } else {
                Err(crate::FormatError::BadMagic)
            }
        };

        fs::write(&new, b"interrupted").unwrap();
        assert_eq!(find_compatible_file(&old), Some(old.clone()));
        assert!(remove_replaced_owned_cache(&old, &new, Kind::Dictionary, validate).is_err());
        fs::remove_file(&new).unwrap();
        fs::write(&staged, b"existing").unwrap();
        assert_eq!(
            copy_owned_cache_to_stage(&old, &staged, Kind::Dictionary, validate)
                .unwrap_err()
                .kind(),
            ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&staged).unwrap(), b"existing");
        fs::remove_file(&staged).unwrap();
        assert!(copy_owned_cache_to_stage(&old, &staged, Kind::AuxCodeTable, validate).is_err());

        let mut changed = legacy.clone();
        changed[..8].copy_from_slice(&MAGIC);
        // 改保留位不影响业务校验，但仍不能删除正文不完全相同的旧文件。
        changed[17] = 1;
        fs::write(&new, &changed).unwrap();
        assert!(!remove_replaced_owned_cache(&old, &new, Kind::Dictionary, validate).unwrap());
        fs::remove_file(&new).unwrap();

        copy_owned_cache_to_stage(&old, &staged, Kind::Dictionary, validate).unwrap();
        fs::hard_link(&staged, &new).unwrap();
        let normalized = fs::read(&new).unwrap();
        assert_eq!(&normalized[..8], &MAGIC);
        assert_eq!(&normalized[8..], &legacy[8..]);
        assert_eq!(find_compatible_file(&old), Some(new.clone()));
        assert!(remove_replaced_owned_cache(&old, &new, Kind::Dictionary, validate).unwrap());
        assert!(!old.exists());
        assert_eq!(fs::read(&external).unwrap(), legacy);
        #[cfg(unix)]
        {
            let symlink = dir.join("redirected.qj");
            std::os::unix::fs::symlink(&external, &symlink).unwrap();
            assert!(
                remove_replaced_owned_cache(&symlink, &new, Kind::Dictionary, validate).is_err()
            );
            assert!(symlink.is_symlink());
            assert_eq!(fs::read(&external).unwrap(), legacy);
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn upgrade_legacy_on_read_converts_qj_and_qjm_then_removes_legacy() {
        let dir = std::env::temp_dir().join(format!("yima-upgrade-read-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let qj = dir.join("sample.qj");
        let mut dict_bytes = Vec::new();
        Writer::new(Kind::Dictionary, &Metadata::default())
            .unwrap()
            .section(*b"TEST", b"hello")
            .write(&mut dict_bytes)
            .unwrap();
        dict_bytes[..8].copy_from_slice(&MAGIC_LEGACY);
        fs::write(&qj, &dict_bytes).unwrap();

        let upgraded = upgrade_legacy_auto(&qj);
        assert_eq!(upgraded, dir.join("sample.ym"));
        assert!(!qj.exists(), "legacy .qj should be deleted");
        assert_eq!(&fs::read(&upgraded).unwrap()[..8], &MAGIC);

        let qjm = dir.join("model.qjm");
        let mut lm_bytes = Vec::new();
        Writer::new(Kind::TrigramModel, &Metadata::default())
            .unwrap()
            .section(*b"TEST", b"lm")
            .write(&mut lm_bytes)
            .unwrap();
        lm_bytes[..8].copy_from_slice(&crate::MAGIC_YIM);
        fs::write(&qjm, &lm_bytes).unwrap();

        let upgraded_lm = upgrade_legacy_auto(&qjm);
        assert_eq!(upgraded_lm, dir.join("model.ymm"));
        assert!(!qjm.exists(), "legacy .qjm should be deleted");
        assert_eq!(&fs::read(&upgraded_lm).unwrap()[..8], &MAGIC);

        let _ = fs::remove_dir_all(&dir);
    }
}
