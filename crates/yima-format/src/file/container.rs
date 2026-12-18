use std::collections::HashMap;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use memmap2::Mmap;
use zerocopy::{FromBytes, Immutable, KnownLayout};

use crate::{
    FORMAT_VERSION, FormatError, Header, Kind, MAGIC, META_TAG, Metadata, SECTION_ALIGN,
    SectionEntry, Table, Text, is_valid_magic,
};

/// 打开的 `.qj` 文件：整个文件一次 mmap，分节按标签取。
#[derive(Debug)]
pub struct Container {
    /// 文件映射，交给取出去的 [`Table`] / [`Text`] 共享。
    map: Arc<Mmap>,

    /// 数据种类。
    kind: Kind,

    /// 文件头 [`Header::reserved`] 第 0 字节的标志位。
    flags: u8,

    /// 标签 → (偏移, 长度)。
    sections: HashMap<[u8; 4], (usize, usize)>,

    /// 第一节解析出来的元数据。
    metadata: Metadata,
}

impl Container {
    /// 打开并校验：魔数、版本、种类、分节表边界、`META` 可解析。
    pub fn open(path: &Path, expected: Kind) -> Result<Self, FormatError> {
        Self::open_impl(path, expected, true)
    }

    /// Inspect container metadata without requesting eager reading of all pages.
    pub fn open_without_prefetch(path: &Path, expected: Kind) -> Result<Self, FormatError> {
        Self::open_impl(path, expected, false)
    }

    fn open_impl(path: &Path, expected: Kind, prefetch: bool) -> Result<Self, FormatError> {
        let file = File::open(path)?;
        // SAFETY: 数据文件只整体替换（写临时文件再改名），从不就地修改；映射期间内容不变。
        let map = Arc::new(unsafe { Mmap::map(&file)? });
        // `advise` 是 unix 专有；Windows 对 >= 1 MiB 的映射后台异步调 `PrefetchVirtualMemory` 预热冷页。
        #[cfg(unix)]
        if prefetch && map.len() <= 8 * 1024 * 1024 {
            let _ = map.advise(memmap2::Advice::WillNeed);
        }
        #[cfg(windows)]
        if prefetch && map.len() >= 1024 * 1024 && map.len() <= 8 * 1024 * 1024 {
            prefetch_mmap_async(Arc::clone(&map));
        }
        Self::from_map(map, expected)
    }

    /// 仅读取文件头与 `META` 分节（约 512 B–2 KB），不创建整文件 `Mmap`；供设置页扫描词库/释义表列表时零内存读取元数据。
    pub fn read_header_meta(path: &Path, expected: Kind) -> Result<(u8, Metadata), FormatError> {
        use std::io::{Read, Seek, SeekFrom};

        let mut file = File::open(path)?;
        let file_len = file.metadata()?.len() as usize;
        let mut header_buf = [0u8; Header::SIZE];
        file.read_exact(&mut header_buf)
            .map_err(|_| FormatError::BadMagic)?;
        let header = Header::ref_from_bytes(&header_buf)
            .copied()
            .map_err(|_| FormatError::BadMagic)?;
        if !is_valid_magic(&header.magic) {
            return Err(FormatError::BadMagic);
        }
        if header.version != FORMAT_VERSION {
            return Err(FormatError::UnsupportedVersion(header.version));
        }
        let kind = Kind::from_code(header.kind).ok_or(FormatError::WrongKind {
            expected,
            found: header.kind,
        })?;
        if kind != expected {
            return Err(FormatError::WrongKind {
                expected,
                found: header.kind,
            });
        }
        let count = header.section_count as usize;
        let table_bytes_len = count
            .checked_mul(SectionEntry::SIZE)
            .ok_or(FormatError::Truncated)?;
        if Header::SIZE + table_bytes_len > file_len || count > 256 {
            return Err(FormatError::Truncated);
        }
        let mut table_buf = vec![0u8; table_bytes_len];
        file.read_exact(&mut table_buf)
            .map_err(|_| FormatError::Truncated)?;
        let entries =
            <[SectionEntry]>::ref_from_bytes(&table_buf).map_err(|_| FormatError::Truncated)?;
        let meta_entry = entries
            .iter()
            .find(|e| e.tag == META_TAG)
            .ok_or(FormatError::MissingSection(META_TAG))?;
        let offset = usize::try_from(meta_entry.offset).map_err(|_| FormatError::Truncated)?;
        let length = usize::try_from(meta_entry.length).map_err(|_| FormatError::Truncated)?;
        if offset % SECTION_ALIGN != 0
            || offset.checked_add(length).is_none_or(|end| end > file_len)
            || length > 1024 * 1024
        {
            return Err(FormatError::Truncated);
        }
        file.seek(SeekFrom::Start(offset as u64))?;
        let mut meta_buf = vec![0u8; length];
        file.read_exact(&mut meta_buf)
            .map_err(|_| FormatError::Truncated)?;
        let text = std::str::from_utf8(&meta_buf).map_err(|_| FormatError::Malformed {
            tag: META_TAG,
            reason: "metadata is not UTF-8",
        })?;
        let metadata = Metadata::from_toml(text)?;
        Ok((header.reserved[0], metadata))
    }

    /// 文件开头是不是 `.qj` 魔数（调用方据此在 TSV 与 `.qj` 之间选加载路径）。
    pub fn is_qj(path: &Path) -> bool {
        use std::io::Read;
        let mut magic = [0u8; MAGIC.len()];
        File::open(path)
            .and_then(|mut f| f.read_exact(&mut magic))
            .is_ok()
            && is_valid_magic(&magic)
    }

    fn from_map(map: Arc<Mmap>, expected: Kind) -> Result<Self, FormatError> {
        let header = Header::ref_from_prefix(&map[..])
            .map(|(h, _)| *h)
            .map_err(|_| FormatError::BadMagic)?;
        if !is_valid_magic(&header.magic) {
            return Err(FormatError::BadMagic);
        }
        if header.version != FORMAT_VERSION {
            return Err(FormatError::UnsupportedVersion(header.version));
        }
        let kind = Kind::from_code(header.kind).ok_or(FormatError::WrongKind {
            expected,
            found: header.kind,
        })?;
        if kind != expected {
            return Err(FormatError::WrongKind {
                expected,
                found: header.kind,
            });
        }
        let count = header.section_count as usize;
        let table_end = count
            .checked_mul(SectionEntry::SIZE)
            .and_then(|len| Header::SIZE.checked_add(len))
            .ok_or(FormatError::Truncated)?;
        let table_bytes = map
            .get(Header::SIZE..table_end)
            .ok_or(FormatError::Truncated)?;
        let entries =
            <[SectionEntry]>::ref_from_bytes(table_bytes).map_err(|_| FormatError::Truncated)?;
        let mut sections = HashMap::with_capacity(count);
        for entry in entries {
            let offset = usize::try_from(entry.offset).map_err(|_| FormatError::Truncated)?;
            let length = usize::try_from(entry.length).map_err(|_| FormatError::Truncated)?;
            if offset % SECTION_ALIGN != 0
                || offset.checked_add(length).is_none_or(|end| end > map.len())
            {
                return Err(FormatError::Truncated);
            }
            sections.insert(entry.tag, (offset, length));
        }
        let &(offset, length) = sections
            .get(&META_TAG)
            .ok_or(FormatError::MissingSection(META_TAG))?;
        let metadata = std::str::from_utf8(&map[offset..offset + length])
            .map_err(|_| FormatError::Malformed {
                tag: META_TAG,
                reason: "metadata is not UTF-8",
            })
            .and_then(|text| Metadata::from_toml(text).map_err(FormatError::from))?;
        Ok(Self {
            map,
            kind,
            flags: header.reserved[0],
            sections,
            metadata,
        })
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// 文件头标志位，见 [`crate::FLAG_KEYS_CANONICAL`]。
    pub fn flags(&self) -> u8 {
        self.flags
    }

    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    /// 原始字节。
    pub fn bytes(&self, tag: [u8; 4]) -> Result<&[u8], FormatError> {
        let &(offset, length) = self
            .sections
            .get(&tag)
            .ok_or(FormatError::MissingSection(tag))?;
        Ok(&self.map[offset..offset + length])
    }

    /// 除新增加的一节外，两份容器的 kind、标志和所有分节字节完全一致。
    pub fn matches_with_added_section(&self, newer: &Self, extra: [u8; 4]) -> bool {
        self.kind == newer.kind
            && self.flags == newer.flags
            && !self.sections.contains_key(&extra)
            && newer.sections.contains_key(&extra)
            && newer.sections.len() == self.sections.len() + 1
            && self
                .sections
                .keys()
                .all(|tag| self.bytes(*tag).ok() == newer.bytes(*tag).ok())
    }

    /// 把已验证容器按 YIMA 格式复制到新文件并加入一个分节。不会替换路径上的文件。
    pub fn write_copy_with_section(
        &self,
        path: &Path,
        extra: [u8; 4],
        bytes: &[u8],
    ) -> Result<(), FormatError> {
        use std::io::{BufWriter, Write};

        if self.sections.contains_key(&extra) {
            return Err(FormatError::Malformed {
                tag: extra,
                reason: "duplicate section tag",
            });
        }
        let mut entries: Vec<_> = self.sections.iter().collect();
        // META 仍然领先，其他分节保持原来的物理顺序。
        entries.sort_by_key(|(tag, (offset, _))| (**tag != META_TAG, *offset));
        let mut sections: Vec<_> = entries
            .into_iter()
            .map(|(tag, (offset, length))| (*tag, &self.map[*offset..*offset + *length]))
            .collect();
        sections.push((extra, bytes));
        let mut out = BufWriter::new(File::options().write(true).create_new(true).open(path)?);
        super::writer::Writer::write_borrowed(self.kind, self.flags, &sections, &mut out)?;
        out.flush()?;
        out.get_ref().sync_all()?;
        Ok(())
    }

    /// 定长结构体数组分节。
    pub fn table<T: FromBytes + Immutable + KnownLayout>(
        &self,
        tag: [u8; 4],
    ) -> Result<Table<T>, FormatError> {
        let &(offset, length) = self
            .sections
            .get(&tag)
            .ok_or(FormatError::MissingSection(tag))?;
        Table::mapped(Arc::clone(&self.map), offset, length).ok_or(FormatError::Malformed {
            tag,
            reason: "length is not a multiple of the element size or misaligned",
        })
    }

    /// UTF-8 文本分节。
    pub fn text(&self, tag: [u8; 4]) -> Result<Text, FormatError> {
        let &(offset, length) = self
            .sections
            .get(&tag)
            .ok_or(FormatError::MissingSection(tag))?;
        Text::mapped(Arc::clone(&self.map), offset, length).ok_or(FormatError::Malformed {
            tag,
            reason: "text is not valid UTF-8",
        })
    }

    /// UTF-8 文本分节：当容器头带 [`crate::FLAG_UTF8_VALIDATED`] 时跳过启动全库 O(N) 扫描。
    pub fn text_trusted(&self, tag: [u8; 4]) -> Result<Text, FormatError> {
        let &(offset, length) = self
            .sections
            .get(&tag)
            .ok_or(FormatError::MissingSection(tag))?;
        if self.flags & crate::FLAG_UTF8_VALIDATED != 0 {
            Text::mapped_trusted(Arc::clone(&self.map), offset, length).ok_or(FormatError::Truncated)
        } else {
            Text::mapped(Arc::clone(&self.map), offset, length).ok_or(FormatError::Malformed {
                tag,
                reason: "text is not valid UTF-8",
            })
        }
    }
}

#[cfg(windows)]
fn prefetch_mmap_async(map: Arc<Mmap>) {
    use core::ffi::{c_char, c_void};

    #[repr(C)]
    struct MemoryRangeEntry {
        virtual_address: *const c_void,
        number_of_bytes: usize,
    }
    type PrefetchFn = unsafe extern "system" fn(*mut c_void, usize, *const MemoryRangeEntry, u32) -> i32;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleA(lpModuleName: *const c_char) -> *mut c_void;
        fn GetProcAddress(hModule: *mut c_void, lpProcName: *const c_char) -> *const c_void;
        fn GetCurrentProcess() -> *mut c_void;
    }

    let _ = std::thread::Builder::new()
        .name("yima-mmap-prefetch".into())
        .spawn(move || unsafe {
            let k32 = GetModuleHandleA(c"kernel32.dll".as_ptr());
            if k32.is_null() {
                return;
            }
            let sym = GetProcAddress(k32, c"PrefetchVirtualMemory".as_ptr());
            if sym.is_null() {
                return;
            }
            let prefetch: PrefetchFn = std::mem::transmute(sym);
            let entry = MemoryRangeEntry {
                virtual_address: map.as_ptr().cast(),
                number_of_bytes: map.len(),
            };
            let _ = prefetch(GetCurrentProcess(), 1, &entry, 0);
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Writer;

    fn sample(name: &str) -> (tempfile_path::TempPath, Metadata) {
        let metadata = Metadata {
            name: "测试".to_owned(),
            license: "MIT".to_owned(),
            entries: 3,
            ..Metadata::default()
        };
        let path = tempfile_path::TempPath::new(name);
        let numbers: [u32; 3] = [1, 2, 3];
        Writer::new(Kind::Dictionary, &metadata)
            .unwrap()
            .section(*b"NUMS", zerocopy::IntoBytes::as_bytes(&numbers[..]))
            .section(*b"TEXT", "你好 world".as_bytes())
            .write_to(&path.0)
            .unwrap();
        (path, metadata)
    }

    #[test]
    fn round_trips_sections_and_metadata() {
        let (path, metadata) = sample("round-trip");
        assert!(Container::is_qj(&path.0));
        let container = Container::open(&path.0, Kind::Dictionary).unwrap();
        assert_eq!(container.metadata(), &metadata);
        let numbers: Table<u32> = container.table(*b"NUMS").unwrap();
        assert_eq!(&*numbers, &[1, 2, 3]);
        let text = container.text(*b"TEXT").unwrap();
        assert_eq!(&*text, "你好 world");
        assert!(matches!(
            container.bytes(*b"NOPE"),
            Err(FormatError::MissingSection(_))
        ));
        // 3 个 u32 当 u64 表读：长度不整除
        assert!(matches!(
            container.table::<u64>(*b"NUMS"),
            Err(FormatError::Malformed { .. })
        ));
    }

    #[test]
    fn flags_round_trip_through_header() {
        let path = tempfile_path::TempPath::new("flags");
        Writer::new(Kind::Dictionary, &Metadata::default())
            .unwrap()
            .flag(crate::FLAG_KEYS_CANONICAL)
            .section(*b"TEXT", "你好".as_bytes())
            .write_to(&path.0)
            .unwrap();
        let container = Container::open(&path.0, Kind::Dictionary).unwrap();
        assert_eq!(container.flags(), crate::FLAG_KEYS_CANONICAL);
    }

    #[test]
    fn rejects_wrong_kind_and_garbage() {
        let (path, _) = sample("wrong-kind");
        assert!(matches!(
            Container::open(&path.0, Kind::LanguageModel),
            Err(FormatError::WrongKind { .. })
        ));
        let garbage = tempfile_path::TempPath::new("garbage");
        std::fs::write(
            &garbage.0,
            b"not a qj file at all, definitely longer than a header",
        )
        .unwrap();
        assert!(!Container::is_qj(&garbage.0));
        assert!(matches!(
            Container::open(&garbage.0, Kind::Dictionary),
            Err(FormatError::BadMagic)
        ));
    }

    #[test]
    fn accepts_new_and_legacy_magic_and_rejects_partial_magic() {
        let (path, metadata) = sample("dual-magic");
        let mut bytes = std::fs::read(&path.0).unwrap();
        assert_eq!(&bytes[..8], &MAGIC);
        assert!(Container::is_qj(&path.0));
        assert_eq!(
            Container::open(&path.0, Kind::Dictionary)
                .unwrap()
                .metadata(),
            &metadata
        );

        bytes[..8].copy_from_slice(&crate::MAGIC_LEGACY);
        let legacy = tempfile_path::TempPath::new("dual-magic-legacy");
        std::fs::write(&legacy.0, &bytes).unwrap();
        assert!(Container::is_qj(&legacy.0));
        let opened = Container::open(&legacy.0, Kind::Dictionary).unwrap();
        assert_eq!(opened.metadata(), &metadata);
        assert_eq!(&*opened.table::<u32>(*b"NUMS").unwrap(), &[1, 2, 3]);

        bytes[..8].copy_from_slice(b"YIMA but");
        let partial = tempfile_path::TempPath::new("dual-magic-partial");
        std::fs::write(&partial.0, &bytes).unwrap();
        assert!(!Container::is_qj(&partial.0));
        assert!(matches!(
            Container::open(&partial.0, Kind::Dictionary),
            Err(FormatError::BadMagic)
        ));
    }

    #[test]
    fn read_header_meta_matches_full_open_without_mapping_body() {
        let metadata = Metadata {
            name: "header-meta-test".into(),
            license: "MIT".into(),
            entries: 42,
            ..Metadata::default()
        };
        let path = tempfile_path::TempPath::new("header-meta");
        Writer::new(Kind::Dictionary, &metadata)
            .unwrap()
            .section(*b"DATA", &[7u8; 4096])
            .write_to(&path.0)
            .unwrap();
        let (_flags, meta_fast) = Container::read_header_meta(&path.0, Kind::Dictionary).unwrap();
        assert_eq!(meta_fast, metadata);
    }

    /// 测试用的临时文件路径，drop 时删除。
    mod tempfile_path {
        use std::path::PathBuf;

        pub struct TempPath(pub PathBuf);

        impl TempPath {
            pub fn new(name: &str) -> Self {
                let dir = std::env::temp_dir().join("yima-format-tests");
                std::fs::create_dir_all(&dir).unwrap();
                Self(dir.join(format!("{name}-{}.qj", std::process::id())))
            }
        }

        impl Drop for TempPath {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
    }
}
