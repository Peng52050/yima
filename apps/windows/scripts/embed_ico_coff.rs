// 纯 Rust COFF .rsrc 生成器：在缺少 rc.exe / windres.exe 的 GNU 环境下，
// 将 .ico 直接打包成合法的 x86_64/x86/aarch64 COFF 目标文件交由 rust-lld 链接进 PE。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const IMAGE_REL_AMD64_ADDR32NB: u16 = 0x0003;
const IMAGE_REL_I386_DIR32NB: u16 = 0x0007;
const IMAGE_REL_ARM64_ADDR32NB: u16 = 0x0002;

/// 尝试将 `ico_path` 作为主图标（#1）编入 COFF `.rsrc` 并通知 Cargo 链接。
pub fn embed_ico_fallback(ico_path: &Path) -> Result<(), String> {
    let ico = fs::read(ico_path)
        .map_err(|e| format!("读取图标文件失败 {}: {e}", ico_path.display()))?;
    if ico.len() < 6 {
        return Err("ICO 文件头不完整".into());
    }
    let reserved = u16::from_le_bytes([ico[0], ico[1]]);
    let ico_type = u16::from_le_bytes([ico[2], ico[3]]);
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if reserved != 0 || ico_type != 1 || count == 0 || ico.len() < 6 + count * 16 {
        return Err("无效的 ICO 文件结构".into());
    }

    // 构造 RT_GROUP_ICON 负载（6 + count * 14）与各 RT_ICON 负载
    let mut group = Vec::with_capacity(6 + count * 14);
    group.extend_from_slice(&ico[..6]);
    let mut icon_payloads = Vec::with_capacity(count);

    for idx in 0..count {
        let dir = &ico[6 + idx * 16..6 + (idx + 1) * 16];
        let size = u32::from_le_bytes([dir[8], dir[9], dir[10], dir[11]]) as usize;
        let offset = u32::from_le_bytes([dir[12], dir[13], dir[14], dir[15]]) as usize;
        if offset + size > ico.len() {
            return Err("ICO 层偏移越界".into());
        }
        group.extend_from_slice(&dir[..12]);
        group.extend_from_slice(&((idx + 1) as u16).to_le_bytes());
        icon_payloads.push(&ico[offset..offset + size]);
    }

    let rsrc_obj = build_coff_rsrc(&icon_payloads, &group)?;
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").ok_or("缺少 OUT_DIR")?);
    let obj_path = out_dir.join("yima_icon_rsrc.o");
    fs::write(&obj_path, rsrc_obj)
        .map_err(|e| format!("写出 COFF 图标资源失败 {}: {e}", obj_path.display()))?;
    println!("cargo:rustc-link-arg-bins={}", obj_path.display());
    Ok(())
}

fn push_dir_header(buf: &mut Vec<u8>, id_entries: u16) {
    buf.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    buf.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    buf.extend_from_slice(&0u16.to_le_bytes()); // MajorVersion
    buf.extend_from_slice(&0u16.to_le_bytes()); // MinorVersion
    buf.extend_from_slice(&0u16.to_le_bytes()); // NumberOfNamedEntries
    buf.extend_from_slice(&id_entries.to_le_bytes()); // NumberOfIdEntries
}

fn push_dir_entry(buf: &mut Vec<u8>, id: u32, offset_or_subdir: u32) {
    buf.extend_from_slice(&id.to_le_bytes());
    buf.extend_from_slice(&offset_or_subdir.to_le_bytes());
}

fn align4(buf: &mut Vec<u8>) {
    while !buf.len().is_multiple_of(4) {
        buf.push(0);
    }
}

fn build_coff_rsrc(icons: &[&[u8]], group: &[u8]) -> Result<Vec<u8>, String> {
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_else(|_| "x86_64".into());
    let (machine, reloc_type) = match arch.as_str() {
        "x86_64" => (0x8664u16, IMAGE_REL_AMD64_ADDR32NB),
        "x86" => (0x014Cu16, IMAGE_REL_I386_DIR32NB),
        "aarch64" => (0xAA64u16, IMAGE_REL_ARM64_ADDR32NB),
        other => return Err(format!("不支持的架构 {other}")),
    };

    let n_icons = icons.len();
    let total_data = n_icons + 1;

    // 精确计算三级目录与数据入口字节偏移（全部 4 字节对齐）
    // Level 1 (Type): 16 + 2 * 8 = 32 bytes (0x00..0x20), ID=3 (RT_ICON) & ID=14 (RT_GROUP_ICON)
    let l1_size = 16 + 2 * 8;
    // Level 2 for RT_ICON (count icons): 16 + n_icons * 8
    let l2_icon_off = l1_size;
    let l2_icon_size = 16 + n_icons * 8;
    // Level 2 for RT_GROUP_ICON (ID 1): 16 + 8 = 24
    let l2_grp_off = l2_icon_off + l2_icon_size;
    let l2_grp_size = 16 + 8;
    // Level 3 Language directories (0x0409): total_data * (16 + 8) = total_data * 24
    let l3_off = l2_grp_off + l2_grp_size;
    let l3_size = total_data * 24;
    // IMAGE_RESOURCE_DATA_ENTRY table: total_data * 16 bytes
    let data_entries_off = l3_off + l3_size;
    let payload_start = data_entries_off + total_data * 16;

    let mut rsrc = Vec::with_capacity(payload_start + icons.iter().map(|p| p.len() + 4).sum::<usize>() + group.len() + 4);
    // Level 1
    push_dir_header(&mut rsrc, 2);
    push_dir_entry(&mut rsrc, 3, (l2_icon_off as u32) | 0x8000_0000);
    push_dir_entry(&mut rsrc, 14, (l2_grp_off as u32) | 0x8000_0000);

    // Level 2: RT_ICON
    push_dir_header(&mut rsrc, n_icons as u16);
    for i in 0..n_icons {
        let lang_off = l3_off + i * 24;
        push_dir_entry(&mut rsrc, (i + 1) as u32, (lang_off as u32) | 0x8000_0000);
    }
    // Level 2: RT_GROUP_ICON
    push_dir_header(&mut rsrc, 1);
    let grp_lang_off = l3_off + n_icons * 24;
    push_dir_entry(&mut rsrc, 1, (grp_lang_off as u32) | 0x8000_0000);

    // Level 3: Language (0x0409 = en-US standard)
    for i in 0..total_data {
        push_dir_header(&mut rsrc, 1);
        let de_off = data_entries_off + i * 16;
        push_dir_entry(&mut rsrc, 0x0409, de_off as u32);
    }

    // Reserve IMAGE_RESOURCE_DATA_ENTRY slots & append payloads
    let data_entries_pos = rsrc.len();
    rsrc.resize(payload_start, 0);

    let mut relocs = Vec::with_capacity(total_data);
    for (i, payload) in icons.iter().chain(std::iter::once(&group)).enumerate() {
        align4(&mut rsrc);
        let p_off = rsrc.len() as u32;
        rsrc.extend_from_slice(payload);

        let entry_pos = data_entries_pos + i * 16;
        // OffsetToData 写入节内偏移，配合 IMAGE_REL_*_ADDR32NB 重定位到模块 RVA
        rsrc[entry_pos..entry_pos + 4].copy_from_slice(&p_off.to_le_bytes());
        rsrc[entry_pos + 4..entry_pos + 8].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        relocs.push(entry_pos as u32);
    }
    align4(&mut rsrc);

    // COFF 封装：20B 文件头 + 40B 节头 + .rsrc 数据 + 10B*N 重定位 + 18B 符号 + 4B 字符串表
    let raw_off = 60u32;
    let reloc_off = raw_off + rsrc.len() as u32;
    let sym_off = reloc_off + (relocs.len() * 10) as u32;

    let mut obj = Vec::with_capacity(sym_off as usize + 22);
    // File Header
    obj.extend_from_slice(&machine.to_le_bytes());
    obj.extend_from_slice(&1u16.to_le_bytes()); // NumberOfSections
    obj.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    obj.extend_from_slice(&sym_off.to_le_bytes());
    obj.extend_from_slice(&1u32.to_le_bytes()); // NumberOfSymbols
    obj.extend_from_slice(&0u16.to_le_bytes()); // SizeOfOptionalHeader
    obj.extend_from_slice(&0u16.to_le_bytes()); // Characteristics

    // Section Header ".rsrc"
    obj.extend_from_slice(b".rsrc\0\0\0");
    obj.extend_from_slice(&0u32.to_le_bytes()); // VirtualSize (0 in object)
    obj.extend_from_slice(&0u32.to_le_bytes()); // VirtualAddress
    obj.extend_from_slice(&(rsrc.len() as u32).to_le_bytes());
    obj.extend_from_slice(&raw_off.to_le_bytes());
    obj.extend_from_slice(&reloc_off.to_le_bytes());
    obj.extend_from_slice(&0u32.to_le_bytes()); // PointerToLinenumbers
    obj.extend_from_slice(&(relocs.len() as u16).to_le_bytes());
    obj.extend_from_slice(&0u16.to_le_bytes()); // NumberOfLinenumbers
    // IMAGE_SCN_CNT_INITIALIZED_DATA (0x40) | IMAGE_SCN_MEM_READ (0x40000000)
    obj.extend_from_slice(&0x4000_0040u32.to_le_bytes());

    // Raw data
    obj.extend_from_slice(&rsrc);

    // Relocations: SymbolTableIndex = 0 (".rsrc")
    for va in relocs {
        obj.extend_from_slice(&va.to_le_bytes());
        obj.extend_from_slice(&0u32.to_le_bytes());
        obj.extend_from_slice(&reloc_type.to_le_bytes());
    }

    // Symbol Table: 1 entry for section ".rsrc" (IMAGE_SYM_CLASS_STATIC = 3)
    obj.extend_from_slice(b".rsrc\0\0\0");
    obj.extend_from_slice(&0u32.to_le_bytes()); // Value
    obj.extend_from_slice(&1i16.to_le_bytes()); // SectionNumber (1-based)
    obj.extend_from_slice(&0u16.to_le_bytes()); // Type
    obj.push(3); // StorageClass = STATIC
    obj.push(0); // NumberOfAuxSymbols

    // String Table length (4 bytes minimum)
    obj.extend_from_slice(&4u32.to_le_bytes());

    Ok(obj)
}
