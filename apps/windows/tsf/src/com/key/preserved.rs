//! 翻译、AI 联想与 Ctrl + Alt + Space 切换中英登记成 TSF **保留键**（preserved key）。
//! 带 Alt 的组合是系统键，不经击键 sink（真机：Ctrl+Alt+T 在 `OnTestKeyDown` 里从没出现过）；
//! 保留键由 TSF 在应用之前匹配、回调 `OnPreservedKey`，UWP 里也一样。翻译组合来自
//! `[shortcut] translate_selection`，激活时读一次配置（AppContainer 读不到用户目录时用缺省 Ctrl+Alt+T）；
//! 切换键来自 `[shortcut] switch_mode`，那个值由 Server 经协议下发（DLL 不读配置文件），变了就地重登记。

use windows::Win32::UI::Input::KeyboardAndMouse::{VK_BACK, VK_SPACE};
use windows::Win32::UI::TextServices::{
    ITfKeystrokeMgr, TF_MOD_ALT, TF_MOD_CONTROL, TF_MOD_SHIFT, TF_PRESERVEDKEY,
};
use windows::core::{GUID, Result};

use yima_ipc::protocol::{KeyEvent, KeyModifiers};
use yima_ipc::{KeyCombo, Modifiers};

use crate::com::log::log;

/// 本保留键的标识，`OnPreservedKey` 按它认。
pub(crate) const GUID_TRANSLATE: GUID = GUID::from_u128(0x5c0a7b12_3d4e_4f60_8a91_2b3c4d5e6f70);

/// 没在组句时打开符号面板翻译组的保留键标识。
pub(crate) const GUID_TRANSLATE_PANEL: GUID =
    GUID::from_u128(0x8d3f2a64_71c5_4b9e_a0d2_6e4b1c9f3a85);

pub(crate) const GUID_PREDICT: GUID = GUID::from_u128(0xe7c13625_b92a_48f0_9e64_673c0a581bd2);

/// 组句中朗读高亮候选的保留键标识。带 Alt 的组合不经普通击键 sink。
pub(crate) const GUID_PRONOUNCE: GUID = GUID::from_u128(0x6b2f9c41_8d7e_4a35_9c61_2f8a5d0e7b93);

/// Ctrl + Alt + Space 中英切换键的保留键标识。
pub(crate) const GUID_SWITCH_MODE: GUID = GUID::from_u128(0x2f6b8c51_9a34_4e7d_b2c8_5d1e0f3a7b64);

/// 可配置的全 / 半角标点切换键。
pub(crate) const GUID_PUNCTUATION: GUID = GUID::from_u128(0xa8e6eafb_d2c5_4db3_96d4_5bfd6432a0d7);

/// 简繁切换保留键标识。
pub(crate) const GUID_TRADITIONAL: GUID = GUID::from_u128(0x9bd77850_55e8_45cd_aa35_1c02ea349001);

/// 轮切方案保留键标识。
pub(crate) const GUID_SWITCH_SCHEME: GUID = GUID::from_u128(0x9bd77850_55e8_45cd_aa35_1c02ea349002);
pub(crate) const GUID_TOGGLE_STATUS_BAR: GUID = GUID::from_u128(0x9bd77850_55e8_45cd_aa35_1c02ea349003);

/// 顶功 42顶/3定 切换保留键标识。
pub(crate) const GUID_DING_MODE: GUID = GUID::from_u128(0x9bd77850_55e8_45cd_aa35_1c02ea349003);

/// 组句期带 Alt 快捷键的动态保留键槽位池（最多 16 个槽位）。
const ALT_COMPOSING_GUID_BASE: u128 = 0x74d1_9b30_4e6a_4c82_9f10_52a8_6c3e_0200;
pub(crate) const ALT_COMPOSING_SLOTS: usize = 16;

pub(crate) const fn alt_composing_guid(slot: usize) -> GUID {
    GUID::from_u128(ALT_COMPOSING_GUID_BASE + slot as u128)
}

pub(crate) fn alt_composing_slot(guid: GUID) -> Option<usize> {
    let offset = guid.to_u128().checked_sub(ALT_COMPOSING_GUID_BASE)?;
    usize::try_from(offset)
        .ok()
        .filter(|&i| i < ALT_COMPOSING_SLOTS)
}

/// 组句中单字模式快捷键的动态保留键标识（只在组句中登记，结束组句立即撤掉）。
pub(crate) const GUID_SINGLE_CHARS: GUID = GUID::from_u128(0x3a74c910_6d2b_4f81_9c52_8e14b7a3d201);

/// 组句中按词跳快捷键的动态保留键标识（只在组句中登记，结束组句立即撤掉）。
pub(crate) const GUID_NEXT_WORD: GUID = GUID::from_u128(0x3a74c910_6d2b_4f81_9c52_8e14b7a3d202);

/// 刚补完一对空成对符号时的瞬态退格保留键标识（仅在刚补完一对空括号时登记，下一键或退格命中立即撤掉）：
/// 系统自带的记事本这类宿主在没组句时不把 `VK_BACK` 送到 `OnTestKeyDown`，靠瞬态保留键在放行退格前顺带删掉补上的右半边。
pub(crate) const GUID_PAIR_BACKSPACE: GUID =
    GUID::from_u128(0x3a74c910_6d2b_4f81_9c52_8e14b7a3d203);

/// 组句中按音节首字母跳光标的 26 个动态保留键基址（`+ 0` = `'a'` .. `+ 25` = `'z'`）。
const SYLLABLE_JUMP_GUID_BASE: u128 = 0x74d1_9b30_4e6a_4c82_9f10_52a8_6c3e_0100;

/// 第 `index`（`0..26`）个小写字母对应的按音节首字母跳转保留键 GUID。
pub(crate) const fn syllable_jump_guid(index: u8) -> GUID {
    GUID::from_u128(SYLLABLE_JUMP_GUID_BASE + index as u128)
}

/// 若 `guid` 属于按音节首字母跳转的 26 个保留键之一，返回对应小写字母 `'a'..='z'`。
pub(crate) fn syllable_jump_letter(guid: GUID) -> Option<char> {
    let raw = guid.to_u128();
    let offset = raw.checked_sub(SYLLABLE_JUMP_GUID_BASE)?;
    (offset < 26).then(|| (b'a' + offset as u8) as char)
}

/// 纯 `Ctrl + 小写字母` 组合（供按音节首字母跳光标的动态保留键登记与事件构造用）。
pub(crate) fn ctrl_letter_combo(letter: char) -> KeyCombo {
    KeyCombo {
        modifiers: Modifiers::CONTROL,
        key: letter.to_ascii_lowercase(),
    }
}

pub(crate) fn register_traditional(
    keystroke: &ITfKeystrokeMgr,
    tid: u32,
    combo: KeyCombo,
) -> Result<()> {
    let description: Vec<u16> = "切换简繁输出（逸码）".encode_utf16().collect();
    unsafe { keystroke.PreserveKey(tid, &GUID_TRADITIONAL, &preserved_key(combo), &description) }
}

pub(crate) fn unregister_traditional(keystroke: &ITfKeystrokeMgr, combo: KeyCombo) {
    let _ = unsafe { keystroke.UnpreserveKey(&GUID_TRADITIONAL, &preserved_key(combo)) };
}

/// msctf.h 的 `TF_MOD_LWIN`（windows crate 没导出）。
const TF_MOD_LWIN: u32 = 0x08;

/// 读 `config.toml` 里的 `[shortcut] translate_selection` 与 `translate_panel` 两个组合；
/// 读不到 / 解析失败用缺省（轻量纯标准库扫描，不拖入 `toml` / `yima-platform`）。
pub(crate) fn load_combos() -> (KeyCombo, KeyCombo) {
    let defaults = (
        KeyCombo::TRANSLATE_DEFAULT,
        KeyCombo::TRANSLATE_PANEL_DEFAULT,
    );
    let Some(path) = yima_ipc::dirs::config_path() else {
        return defaults;
    };
    match std::fs::read_to_string(&path) {
        Ok(content) => parse_translate_combos(&content, defaults),
        Err(error) => {
            log(&format!("读配置取翻译快捷键失败，用缺省: {error}"));
            defaults
        }
    }
}

fn parse_translate_combos(content: &str, defaults: (KeyCombo, KeyCombo)) -> (KeyCombo, KeyCombo) {
    let mut in_shortcut = false;
    let mut selection = defaults.0;
    let mut panel = defaults.1;
    for raw in content.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_shortcut = line[1..line.len() - 1].trim() == "shortcut";
            continue;
        }
        if !in_shortcut {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let value = val.trim().trim_matches('"').trim_matches('\'');
        match key.trim() {
            "translate_selection" => {
                if let Ok(combo) = value.parse::<KeyCombo>() {
                    selection = combo;
                }
            }
            "translate_panel" => {
                if let Ok(combo) = value.parse::<KeyCombo>() {
                    panel = combo;
                }
            }
            _ => {}
        }
    }
    (selection, panel)
}

/// Ctrl + Alt + Space 的 `TF_PRESERVEDKEY`。不用 Ctrl + Space：中文 Windows 把它绑成系统的
/// 「输入法/非输入法切换」，系统先截走，保留键收不到。
fn switch_mode_key() -> TF_PRESERVEDKEY {
    TF_PRESERVEDKEY {
        uVKey: VK_SPACE.0 as u32,
        uModifiers: TF_MOD_CONTROL | TF_MOD_ALT,
    }
}

/// 登记 Ctrl + Alt + Space 为中英切换保留键（`switch_mode` 勾了它时）。
pub(crate) fn register_switch_mode(keystroke: &ITfKeystrokeMgr, tid: u32) -> Result<()> {
    let description: Vec<u16> = "切换中英文（逸码）".encode_utf16().collect();
    unsafe { keystroke.PreserveKey(tid, &GUID_SWITCH_MODE, &switch_mode_key(), &description) }
}

pub(crate) fn unregister_switch_mode(keystroke: &ITfKeystrokeMgr) {
    let _ = unsafe { keystroke.UnpreserveKey(&GUID_SWITCH_MODE, &switch_mode_key()) };
}

fn preserved_key(combo: KeyCombo) -> TF_PRESERVEDKEY {
    let m = combo.modifiers;
    let mut modifiers = 0;
    if m.control {
        modifiers |= TF_MOD_CONTROL;
    }
    if m.option {
        modifiers |= TF_MOD_ALT;
    }
    if m.shift {
        modifiers |= TF_MOD_SHIFT;
    }
    if m.command {
        modifiers |= TF_MOD_LWIN;
    }
    TF_PRESERVEDKEY {
        uVKey: virtual_key(combo),
        uModifiers: modifiers,
    }
}

pub(crate) fn register(
    keystroke: &ITfKeystrokeMgr,
    tid: u32,
    guid: &GUID,
    combo: KeyCombo,
    description: &str,
) -> Result<()> {
    let key = preserved_key(combo);
    let description: Vec<u16> = description.encode_utf16().collect();
    unsafe { keystroke.PreserveKey(tid, guid, &key, &description) }
}

pub(crate) fn unregister(keystroke: &ITfKeystrokeMgr, guid: &GUID, combo: KeyCombo) {
    let key = preserved_key(combo);
    let _ = unsafe { keystroke.UnpreserveKey(guid, &key) };
}

/// 保留键命中时喂给 Server 的按键：Router 按字符 + 物理修饰键与配置比对。
pub(crate) fn key_event(combo: KeyCombo, english_mode: bool) -> KeyEvent {
    let m = combo.modifiers;
    KeyEvent::new(
        virtual_key(combo),
        Some(combo.key),
        KeyModifiers {
            ctrl: m.control,
            shift: m.shift,
            alt: m.option,
            win: m.command,
            caps: false,
            english_mode,
            vietnamese_mode: false,
        },
    )
}

pub(crate) fn register_punctuation(
    keystroke: &ITfKeystrokeMgr,
    tid: u32,
    combo: KeyCombo,
) -> Result<()> {
    let description: Vec<u16> = "切换全半角标点（逸码）".encode_utf16().collect();
    unsafe { keystroke.PreserveKey(tid, &GUID_PUNCTUATION, &preserved_key(combo), &description) }
}

pub(crate) fn unregister_punctuation(keystroke: &ITfKeystrokeMgr, combo: KeyCombo) {
    let _ = unsafe { keystroke.UnpreserveKey(&GUID_PUNCTUATION, &preserved_key(combo)) };
}

fn pair_backspace_key() -> TF_PRESERVEDKEY {
    TF_PRESERVEDKEY {
        uVKey: u32::from(VK_BACK.0),
        uModifiers: 0,
    }
}

pub(crate) fn register_pair_backspace(keystroke: &ITfKeystrokeMgr, tid: u32) -> Result<()> {
    let description: Vec<u16> = "空对成对符号退格双删（逸码）".encode_utf16().collect();
    unsafe {
        keystroke.PreserveKey(
            tid,
            &GUID_PAIR_BACKSPACE,
            &pair_backspace_key(),
            &description,
        )
    }
}

pub(crate) fn unregister_pair_backspace(keystroke: &ITfKeystrokeMgr) {
    let _ = unsafe { keystroke.UnpreserveKey(&GUID_PAIR_BACKSPACE, &pair_backspace_key()) };
}

fn virtual_key(combo: KeyCombo) -> u32 {
    combo.virtual_key()
}

#[cfg(test)]
mod tests {
    use super::{ctrl_letter_combo, preserved_key, syllable_jump_guid, syllable_jump_letter};
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_OEM_PERIOD;
    use windows::Win32::UI::TextServices::{TF_MOD_CONTROL, TF_MOD_SHIFT};

    #[test]
    fn punctuation_combo_uses_period_virtual_key_instead_of_delete() {
        // '.' 的 ASCII 码是 0x2E（VK_DELETE），不能拿来登记句号保留键。
        let key = preserved_key("ctrl+shift+.".parse().unwrap());
        assert_eq!(key.uVKey, u32::from(VK_OEM_PERIOD.0));
        assert_eq!(key.uModifiers, TF_MOD_CONTROL | TF_MOD_SHIFT);
        assert_eq!(preserved_key("ctrl+t".parse().unwrap()).uVKey, b'T' as u32);
    }

    #[test]
    fn syllable_jump_guids_round_trip_all_letters() {
        for index in 0..26u8 {
            let letter = (b'a' + index) as char;
            let guid = syllable_jump_guid(index);
            assert_eq!(syllable_jump_letter(guid), Some(letter));
            let key = preserved_key(ctrl_letter_combo(letter));
            assert_eq!(key.uVKey, u32::from(b'A' + index));
            assert_eq!(key.uModifiers, TF_MOD_CONTROL);
        }
        assert_eq!(syllable_jump_letter(super::GUID_SINGLE_CHARS), None);
        assert_eq!(syllable_jump_letter(super::GUID_NEXT_WORD), None);
        assert_eq!(syllable_jump_letter(super::GUID_TRANSLATE), None);
    }
}
