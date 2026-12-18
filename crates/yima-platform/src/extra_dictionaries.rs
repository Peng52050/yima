//! 附加词库：随包的领域词库与用户目录里导入、下载的 `.ym`、`.qj` 或 TSV。
//! 文件（`custom/dicts/` 与 `downloads/dicts/`，按 `[dictionaries] disabled` 过滤），加载后一起接到 Engine 上。
//! 通用大词库（[`GENERAL_DICTIONARY`]）不管在哪都标成补充词库（排序低主词库一档，见 `Dictionary::set_secondary`）；随包的那本缺省打开、列进 `disabled` 才关。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::DictionariesConfig;
use yima_dictionary::{Dictionary, GENERAL_DICTIONARY};

/// 目录里能加载的扩展名，靠前的优先：同名的 `.ym` / `.qj` / `.tsv` 依次降级。
const EXTENSIONS: [&str; 3] = ["ym", "qj", "tsv"];

/// 可加载文件的快照：用于发现新增、移除与同名更新，不读取词库正文。
pub fn snapshot(dir: &Path) -> Vec<(PathBuf, Option<SystemTime>, u64)> {
    variants(dir)
        .into_iter()
        .filter_map(|(_, _, path)| {
            let metadata = std::fs::metadata(&path).ok()?;
            Some((path, metadata.modified().ok(), metadata.len()))
        })
        .collect()
}

/// 列出目录里的词库文件（按文件名排序，同名只留优先扩展名的那个），返回 (文件名不含扩展名, 路径)。目录不存在就是空。
/// 以 `.` 开头的隐藏文件跳过：macOS 打包 / 拷贝带出的 `._*` 元数据不是词库。
pub fn list(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut files = variants(dir);
    files.dedup_by(|a, b| a.0 == b.0);
    files
        .into_iter()
        .map(|(stem, _, path)| (stem, path))
        .collect()
}

fn variants(dir: &Path) -> Vec<(String, usize, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(String, usize, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let p = entry.path();
            let name = p.file_name()?.to_str()?;
            if name.starts_with('.') {
                return None;
            }
            let ty = entry.file_type().ok()?;
            if !(ty.is_file() || ty.is_symlink() && p.is_file()) {
                return None;
            }
            let extension = p.extension()?.to_str()?;
            let rank = EXTENSIONS.iter().position(|e| *e == extension)?;
            let stem = p.file_stem()?.to_str()?.to_owned();
            Some((stem, rank, p))
        })
        .collect();
    files.sort();
    files
}

/// 加载没被关掉的词库：先随包领域词库，再用户目录（导入的、下载的）。坏文件只记日志、跳过：一本词库坏了不能拖垮输入法。
/// 随包里有通用大词库时，用户目录里同名的那本（从下载列表装的）不再加载，免得同一批词挂两份。
pub fn load(
    bundled_dir: Option<&Path>,
    user_dirs: &[&Path],
    config: &DictionariesConfig,
) -> Vec<Dictionary> {
    let mut loaded = Vec::new();
    let mut seen_stems: HashSet<String> = HashSet::new();
    if !config.independent_main_dict
        && let Some(dir) = bundled_dir
    {
        for candidates in variants(dir).chunk_by(|a, b| a.0 == b.0) {
            let stem = &candidates[0].0;
            if stem == GENERAL_DICTIONARY {
                if config.is_enabled(stem)
                    && let Some(dictionary) = open_first(candidates, false)
                {
                    seen_stems.insert(stem.clone());
                    loaded.push(dictionary);
                }
                continue;
            }
            if !config.is_domain_enabled(stem) {
                tracing::debug!(name = %stem, "bundled domain dictionary off, skipped");
                continue;
            }
            if let Some(dictionary) = open_first(candidates, false) {
                seen_stems.insert(stem.clone());
                loaded.push(dictionary);
            }
        }
    }
    for dir in user_dirs {
        for candidates in variants(dir).chunk_by(|a, b| a.0 == b.0) {
            let (stem, _, path) = &candidates[0];
            if config.independent_main_dict && stem == GENERAL_DICTIONARY {
                tracing::debug!(name = %stem, "independent_main_dict on, general dictionary skipped");
                continue;
            }
            if !config.is_enabled(stem) {
                tracing::debug!(name = %stem, "extra dictionary disabled, skipped");
                continue;
            }
            if seen_stems.contains(stem.as_str()) {
                tracing::debug!(file = %path.display(), stem = %stem, "duplicate dictionary stem skipped");
                continue;
            }
            if let Some(dictionary) = open_first(candidates, stem != GENERAL_DICTIONARY) {
                seen_stems.insert(stem.clone());
                loaded.push(dictionary);
            }
        }
    }
    loaded
}

fn open_first(candidates: &[(String, usize, PathBuf)], is_user: bool) -> Option<Dictionary> {
    candidates
        .iter()
        .find_map(|(stem, rank, path)| open(stem, path, *rank < 2, is_user))
}

fn open(stem: &str, path: &Path, packed: bool, is_user: bool) -> Option<Dictionary> {
    let migrated;
    let load_path = if packed {
        migrated = yima_format::upgrade_legacy_on_read(path, yima_format::Kind::Dictionary, |p| {
            Dictionary::open_qj(p).map(|_| ())
        });
        migrated.as_path()
    } else {
        path
    };
    let result = if packed {
        Dictionary::open_qj(load_path)
    } else {
        Dictionary::from_path(load_path)
    };
    match result {
        Ok(mut dictionary) => {
            dictionary.set_secondary(stem == GENERAL_DICTIONARY);
            dictionary.set_user(is_user);
            tracing::info!(
                name = %dictionary.metadata().map_or(stem, |m| m.name.as_str()),
                file = %load_path.display(),
                entries = dictionary.len(),
                license = %dictionary.metadata().map_or("", |m| m.license.as_str()),
                "extra dictionary loaded"
            );
            Some(dictionary)
        }
        Err(error) => {
            tracing::warn!(file = %load_path.display(), %error, "extra dictionary could not be loaded");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Scratch;

    #[test]
    fn list_prefers_packed_over_tsv_with_same_stem() {
        let dir = std::env::temp_dir().join(format!("yima-extra-dicts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["idioms.qj", "idioms.tsv", "food.tsv", "notes.txt"] {
            std::fs::write(dir.join(name), b"").unwrap();
        }

        let listed = list(&dir);
        let names: Vec<(&str, &str)> = listed
            .iter()
            .map(|(stem, path)| (stem.as_str(), path.file_name().unwrap().to_str().unwrap()))
            .collect();
        assert_eq!(names, [("food", "food.tsv"), ("idioms", "idioms.qj")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_skips_hidden_files() {
        let dir = std::env::temp_dir().join(format!("yima-dot-dicts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["._idioms.qj", ".hidden.qj", "idioms.qj"] {
            std::fs::write(dir.join(name), b"").unwrap();
        }

        let listed = list(&dir);
        let names: Vec<(&str, &str)> = listed
            .iter()
            .map(|(stem, path)| (stem.as_str(), path.file_name().unwrap().to_str().unwrap()))
            .collect();
        assert_eq!(names, [("idioms", "idioms.qj")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 通用大词库在用户目录里（设置里下载的）时也按补充词库排在主词库后面；别的用户词库照常。
    #[test]
    fn general_dictionary_in_user_dir_stays_secondary() {
        let dir = std::env::temp_dir().join(format!("yima-user-general-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("{GENERAL_DICTIONARY}.tsv")),
            "按照规定\tan zhao gui ding\t10\n",
        )
        .unwrap();
        std::fs::write(dir.join("law.tsv"), "合同法\the tong fa\t10\n").unwrap();

        let loaded = load(None, &[dir.as_path()], &DictionariesConfig::default());
        let secondary: Vec<bool> = loaded.iter().map(Dictionary::is_secondary).collect();
        assert_eq!(secondary, [true, false]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 随包和用户目录里都有通用大词库时只挂随包那本；随包的被关掉时用户那本也不挂（同一个开关）。
    #[test]
    fn bundled_general_dictionary_shadows_user_copy() {
        let root =
            std::env::temp_dir().join(format!("yima-bundled-general-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (bundled, user) = (root.join("bundled"), root.join("user"));
        for dir in [&bundled, &user] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(
                dir.join(format!("{GENERAL_DICTIONARY}.tsv")),
                "按照规定\tan zhao gui ding\t10\n",
            )
            .unwrap();
        }
        std::fs::write(user.join("law.tsv"), "合同法\the tong fa\t10\n").unwrap();

        let loaded = load(
            Some(&bundled),
            &[user.as_path()],
            &DictionariesConfig::default(),
        );
        let secondary: Vec<bool> = loaded.iter().map(Dictionary::is_secondary).collect();
        assert_eq!(secondary, [true, false]);

        let off = DictionariesConfig {
            disabled: vec![GENERAL_DICTIONARY.to_owned()],
            ..DictionariesConfig::default()
        };
        let loaded = load(Some(&bundled), &[user.as_path()], &off);
        let secondary: Vec<bool> = loaded.iter().map(Dictionary::is_secondary).collect();
        assert_eq!(secondary, [false]);
        let _ = std::fs::remove_dir_all(&root);
    }
    #[test]
    fn corrupt_new_dictionary_cannot_shadow_good_legacy_or_tsv() {
        let dir = Scratch::new("extra-dict-variants");
        let legacy = dir.0.join("general.qj");
        let preferred = dir.0.join("general.ym");
        let tsv = dir.0.join("general.tsv");
        Dictionary::parse(
            "旧词	jiu ci	10
",
        )
        .unwrap()
        .write_qj(&legacy, &yima_format::Metadata::default())
        .unwrap();
        let mut historical = std::fs::read(&legacy).unwrap();
        historical[..8].copy_from_slice(b"QINGJIAN");
        std::fs::write(&legacy, historical).unwrap();
        std::fs::write(
            &tsv,
            "后备	hou bei	10
",
        )
        .unwrap();
        // 看起来是合法 TSV 的坏二进制也不能越过真正的旧容器。
        std::fs::write(
            &preferred,
            "伪装	wei zhuang	10
",
        )
        .unwrap();
        let words = |syllables: &[&str]| {
            let dictionaries = load(None, &[&dir.0], &DictionariesConfig::default());
            assert_eq!(dictionaries.len(), 1);
            dictionaries[0]
                .lookup(syllables, false)
                .into_iter()
                .map(|m| m.text.to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(words(&["jiu", "ci"]), ["旧词"]);
        assert!(words(&["wei", "zhuang"]).is_empty());
        assert_eq!(snapshot(&dir.0).len(), 3);
        std::fs::write(&legacy, b"QINGJIANbad").unwrap();
        assert_eq!(words(&["hou", "bei"]), ["后备"]);
        Dictionary::parse(
            "新词	xin ci	10
",
        )
        .unwrap()
        .write_qj(&preferred, &yima_format::Metadata::default())
        .unwrap();
        assert_eq!(words(&["xin", "ci"]), ["新词"]);
        assert!(legacy.is_file() && tsv.is_file());
    }

    #[test]
    fn broken_bundled_general_keeps_usable_user_general() {
        let bundled = Scratch::new("extra-bundled-bad");
        let user = Scratch::new("extra-user-good");
        std::fs::write(bundled.0.join("general.ym"), b"broken").unwrap();
        std::fs::write(
            user.0.join("general.tsv"),
            "回退	hui tui	10
",
        )
        .unwrap();
        let dictionaries = load(Some(&bundled.0), &[&user.0], &DictionariesConfig::default());
        assert_eq!(dictionaries.len(), 1);
        assert!(dictionaries[0].is_secondary());
        assert_eq!(
            dictionaries[0].lookup(&["hui", "tui"], false)[0].text,
            "回退"
        );
    }

    #[test]
    fn independent_main_dict_skips_bundled_and_general_dictionaries() {
        let bundled = Scratch::new("extra-ind-bundled");
        let user = Scratch::new("extra-ind-user");
        std::fs::write(bundled.0.join("general.tsv"), "大库\tda ku\t10\n").unwrap();
        std::fs::write(user.0.join("general.tsv"), "下载大库\txia zai\t10\n").unwrap();
        std::fs::write(user.0.join("personal.tsv"), "个人\tge ren\t10\n").unwrap();

        let cfg = DictionariesConfig {
            independent_main_dict: true,
            ..DictionariesConfig::default()
        };
        let loaded = load(Some(&bundled.0), &[&user.0], &cfg);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].lookup(&["ge", "ren"], false)[0].text, "个人");
        assert!(loaded[0].lookup(&["da", "ku"], false).is_empty());
        assert!(loaded[0].lookup(&["xia", "zai"], false).is_empty());
    }
}
