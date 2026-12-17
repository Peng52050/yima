use zerocopy::{FromBytes, Immutable, IntoBytes, KnownLayout};

/// 文件头魔数（新版为 `YIMA\0\0\0\0`，兼容历史 `QINGJIAN`）。
pub const MAGIC: [u8; 8] = *b"YIMA\0\0\0\0";

/// 历史文件头魔数（`.qj` / `.qjm` 随包与旧缓存文件仍用此魔数）。
pub const MAGIC_LEGACY: [u8; 8] = *b"QINGJIAN";

/// 历史兼容短魔数（`YIM\0\0\0\0\0`）。
pub const MAGIC_YIM: [u8; 8] = *b"YIM\0\0\0\0\0";

/// 校验 8 字节魔数是否合法（同时接受 `YIMA\0\0\0\0`、`YIM\0\0\0\0\0` 与历史 `QINGJIAN`）。
#[inline]
pub fn is_valid_magic(magic: &[u8; 8]) -> bool {
    *magic == MAGIC || *magic == MAGIC_YIM || *magic == MAGIC_LEGACY
}

/// 当前格式版本。布局不兼容时加一，读旧版本的代码按需保留。
pub const FORMAT_VERSION: u16 = 1;

/// [`Header::reserved`] 第 0 字节的标志位：里面的拼音键已经规范化（没有 `lue`/`nue` 这类旧写法）。
///
/// 打开词库时据此跳过"全键扫一遍判断是否旧格式"的 O(全库) 检查；旧文件这一位是 0，仍走扫描。
pub const FLAG_KEYS_CANONICAL: u8 = 1 << 0;

/// [`Header::reserved`] 第 0 字节的标志位：字符串分节（`TEXT`/`KEYS`/`TONE`）写入时已确保为有效 UTF-8，
/// 打开 mmap 容器时可跳过全库 O(N) 的 `simdutf8` 冷页扫描。
pub const FLAG_UTF8_VALIDATED: u8 = 1 << 1;

/// 文件头，32 字节，紧跟着 `section_count` 条 [`crate::SectionEntry`]。
#[derive(Debug, Clone, Copy, FromBytes, IntoBytes, Immutable, KnownLayout)]
#[repr(C)]
pub struct Header {
    /// [`MAGIC`]（读端亦兼容 [`MAGIC_LEGACY`]）。
    pub magic: [u8; 8],

    /// [`FORMAT_VERSION`]。
    pub version: u16,

    /// 数据种类，见 [`crate::Kind`]。
    pub kind: u16,

    /// 分节数。
    pub section_count: u32,

    /// 留给以后（校验和、标志位），现在全零。
    pub reserved: [u8; 16],
}

impl Header {
    pub const SIZE: usize = size_of::<Self>();
}
