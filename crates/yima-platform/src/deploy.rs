//! 全量静态资源二进制化部署检测与热重载触发（`WG.8`）。
//!
//! 仅在启动、打开设置页或用户点击「立即重新部署」时做轻量 `(mtime, size)` 检查，
//! 运行期 `YimaServer` 不再周期扫盘与哈希。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::scheme_dict_cache::rime_tree::{
    compile_scheme_rime_bundle_in, scheme_bundle_needs_deploy_in,
};
use crate::{Config, UserDirs};

const SOURCE_SYMBOL_NAMES: &[&str] = &["symbols.yaml", "symbols.yml", "symbols.txt"];
const SOURCE_TIPS_NAMES: &[&str] = &["tips_show.txt", "tips.txt", "tips.yaml", "tips.yml", "tips.tsv"];

#[derive(Debug, Clone, Default)]
pub struct DeployCheckReport {
    pub dirty_items: Vec<String>,
}

impl DeployCheckReport {
    pub fn is_dirty(&self) -> bool {
        !self.dirty_items.is_empty()
    }
}

#[derive(Debug, Clone, Default)]
pub struct DeploySummary {
    pub migrated: usize,
    pub compiled_schemes: usize,
    pub compiled_symbols: usize,
    pub compiled_tips: usize,
    pub total_entries: usize,
}

fn modified_time(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

fn find_first_existing(dir: &Path, names: &[&str]) -> Option<PathBuf> {
    names
        .iter()
        .map(|name| dir.join(name))
        .find(|p| p.is_file())
}

fn is_newer_than(src: &Path, bin: &Path) -> bool {
    let Some(src_t) = modified_time(src) else {
        return false;
    };
    let Some(bin_t) = modified_time(bin) else {
        return true;
    };
    src_t > bin_t
}

/// 检查方案词库、符号源文件、Tips 等是否比当前二进制缓存更新。
/// 仅执行轻量 `stat` 比较，不读大文件内容也不算哈希。
pub fn check_dirty(user: &UserDirs) -> DeployCheckReport {
    check_dirty_for(user, &Config::default())
}

/// 按指定 `config`（含 `[general] schemes_dir` 外部方案目录）检查需要部署的项；外部目录的 `build/` 统一检查本地 `user/schemes/<id>/build/`。
pub fn check_dirty_for(user: &UserDirs, config: &Config) -> DeployCheckReport {
    let mut dirty_items = Vec::new();
    let local_schemes_dir = user.root().join("schemes");
    let schemes_dir = user.schemes_dir(&config.general.schemes_dir);

    // 1. 全局 public/（始终在本地 user/schemes/public/）
    let public_dir = local_schemes_dir.join(yima_core::SYMBOLS_SHARED_DIR);
    if public_dir.is_dir() {
        if let Some(src) = find_first_existing(&public_dir, SOURCE_SYMBOL_NAMES)
            && is_newer_than(&src, &public_dir.join(yima_core::SYMBOLS_BIN_FILE))
        {
            dirty_items.push("public/symbols".to_owned());
        }
        if let Some(src) = find_first_existing(&public_dir, SOURCE_TIPS_NAMES)
            && is_newer_than(&src, &public_dir.join(yima_core::TIPS_BIN_FILE))
        {
            dirty_items.push("public/tips".to_owned());
        }
    }

    // 2. 各自定义方案 `<id>/`（扫描配置生效的 schemes_dir，而 build/ 与局部覆写均定位在本地）
    if schemes_dir.is_dir() {
        for (id, dir) in
            crate::code_schemes::collect_candidate_dirs(&schemes_dir, Some(&local_schemes_dir))
        {
            let build_dir = user.scheme_build_dir(&id, &dir);
            let ovr = user
                .is_external_scheme_dir(&dir)
                .then(|| user.scheme_override_toml_dir(&id, &dir));
            if scheme_bundle_needs_deploy_in(&dir, &build_dir, ovr.as_deref()) {
                dirty_items.push(format!("{id}/rime-bundle"));
            }
            if let Some(src) = find_first_existing(&dir, SOURCE_SYMBOL_NAMES)
                && is_newer_than(&src, &build_dir.join(yima_core::SYMBOLS_BIN_FILE))
            {
                dirty_items.push(format!("{id}/symbols"));
            }
        }
    }

    DeployCheckReport { dirty_items }
}

/// 一键执行全量部署：归口旧版文件 + 编译所有过期的方案词库树 / 符号表 / Tips 为二进制（外部目录只读，编译产物统一落在本地 `user/schemes/<id>/build/`）。
pub fn deploy_all(user: &UserDirs, config: &Config) -> Result<DeploySummary, String> {
    let mut summary = DeploySummary::default();
    let local_schemes_dir = user.root().join("schemes");
    let schemes_dir = user.schemes_dir(&config.general.schemes_dir);

    if local_schemes_dir.is_dir()
        && let Ok(n) = yima_core::migrate_legacy_scheme_files(&local_schemes_dir)
    {
        summary.migrated = n;
    }

    let public_dir = local_schemes_dir.join(yima_core::SYMBOLS_SHARED_DIR);
    let _ = fs::create_dir_all(&public_dir);
    if let Some(src) = find_first_existing(&public_dir, SOURCE_SYMBOL_NAMES) {
        let dst = public_dir.join(yima_core::SYMBOLS_BIN_FILE);
        if is_newer_than(&src, &dst) {
            let count = yima_core::compile_symbols_to_bin(&src, &dst)
                .map_err(|e| format!("编译全局符号表失败: {e}"))?;
            summary.compiled_symbols += 1;
            summary.total_entries += count;
        }
    }
    if let Some(src) = find_first_existing(&public_dir, SOURCE_TIPS_NAMES) {
        let dst = public_dir.join(yima_core::TIPS_BIN_FILE);
        if is_newer_than(&src, &dst) {
            let count = yima_core::compile_tips_to_bin(&src, &dst)?;
            summary.compiled_tips += 1;
            summary.total_entries += count;
        }
    }

    if schemes_dir.is_dir() {
        for (id, dir) in
            crate::code_schemes::collect_candidate_dirs(&schemes_dir, Some(&local_schemes_dir))
        {
            let build_dir = user.scheme_build_dir(&id, &dir);
            let ovr = user
                .is_external_scheme_dir(&dir)
                .then(|| user.scheme_override_toml_dir(&id, &dir));
            if scheme_bundle_needs_deploy_in(&dir, &build_dir, ovr.as_deref()) {
                let stats = compile_scheme_rime_bundle_in(
                    &local_schemes_dir,
                    &dir,
                    &build_dir,
                    ovr.as_deref(),
                    &id,
                )?;
                summary.compiled_schemes += 1;
                summary.total_entries += stats.lexicon_entries
                    + stats.shortcodes_entries
                    + stats.semicolon_entries
                    + stats.aux_entries;
            }
            if let Some(src) = find_first_existing(&dir, SOURCE_SYMBOL_NAMES) {
                let _ = fs::create_dir_all(&build_dir);
                let dst = build_dir.join(yima_core::SYMBOLS_BIN_FILE);
                if is_newer_than(&src, &dst) {
                    let count = yima_core::compile_symbols_to_bin(&src, &dst)
                        .map_err(|e| format!("编译方案「{id}」符号表失败: {e}"))?;
                    summary.compiled_symbols += 1;
                    summary.total_entries += count;
                }
            }
        }
    }

    Ok(summary)
}

/// 通过 Windows 命名管道通知正在运行的 `YimaServer` 立即重载已编译二进制资源。
#[cfg(windows)]
pub fn send_reload_binaries() -> io::Result<()> {
    let user = yima_ipc::pipe::UserSid::current()?;
    let pipe = yima_ipc::pipe::pipe_name(&user)?;
    let mut file = fs::OpenOptions::new().read(true).write(true).open(&pipe)?;
    yima_ipc::protocol::write_message(
        &mut file,
        &yima_ipc::protocol::ClientMessage::ReloadBinaries {
            session: yima_ipc::protocol::SessionId(0),
        },
    )
    .map_err(io::Error::other)?;
    Ok(())
}

#[cfg(not(windows))]
pub fn send_reload_binaries() -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_dirty_rime_and_symbols_and_clears_after_deploy_all() {
        let root = std::env::temp_dir().join(format!(
            "yima-deploy-check-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let user = UserDirs::at(root.clone());
        user.prepare();
        let scheme = user.root().join("schemes").join("demo");
        fs::create_dir_all(&scheme).unwrap();
        fs::write(
            scheme.join("demo.dict.yaml"),
            "name: demo\nversion: \"1.0\"\nsort: by_weight\n...\n测试\tce shi\t500\n",
        )
        .unwrap();
        let public = user.root().join("schemes").join("public");
        fs::create_dir_all(&public).unwrap();
        fs::write(
            public.join("symbols.txt"),
            "/xh\t★\n",
        )
        .unwrap();

        let before = check_dirty(&user);
        assert!(before.is_dirty());
        assert!(before.dirty_items.iter().any(|s| s.contains("demo/rime-bundle")));
        assert!(before.dirty_items.iter().any(|s| s.contains("public/symbols")));

        let summary = deploy_all(&user, &Config::default()).unwrap();
        assert_eq!(summary.compiled_schemes, 1);
        assert_eq!(summary.compiled_symbols, 1);

        let after = check_dirty(&user);
        assert!(!after.is_dirty(), "remaining dirty items: {:?}", after.dirty_items);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn external_chinese_schemes_build_strictly_in_local_user_dir() {
        let root = std::env::temp_dir().join(format!(
            "yima-ext-scheme-isolation-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let user_root = root.join("user");
        let ext_root = root.join("external_schemes");
        let wrapper_inner = ext_root.join("雾凇拼音 2026 [基础版]/rime_ice");
        fs::create_dir_all(wrapper_inner.join("cn_dicts")).unwrap();
        fs::write(
            wrapper_inner.join("rime_ice.schema.yaml"),
            "schema:\n  schema_id: rime_ice\n  name: 雾凇拼音\ntranslator:\n  dictionary: rime_ice\n",
        )
        .unwrap();
        fs::write(
            wrapper_inner.join("rime_ice.dict.yaml"),
            "---\nname: rime_ice\nimport_tables:\n  - cn_dicts/zi\n...\n",
        )
        .unwrap();
        fs::write(
            wrapper_inner.join("cn_dicts/zi.dict.yaml"),
            "---\nname: zi\n...\n啊\ta;ui\t241941\n",
        )
        .unwrap();
        // 放置模板 scheme.toml（type = "", name = "自定义方案范例"），验证不再阻断 Rime 自动识别
        fs::write(
            wrapper_inner.join("scheme.toml"),
            "id = \"custom\"\nname = \"自定义方案范例\"\ntype = \"\"\n",
        )
        .unwrap();

        // 零配置中文形码目录 + 中文 TSV 文件名
        let shape_dir = ext_root.join("纯中文形码");
        fs::create_dir_all(&shape_dir).unwrap();
        fs::write(shape_dir.join("五笔单字.tsv"), "工\taaaa\t100\n").unwrap();

        let user = UserDirs::at(user_root.clone());
        user.prepare();

        let mut cfg = Config::default();
        cfg.general.schemes_dir = ext_root.to_string_lossy().into_owned();

        let aux = crate::aux_schemes::list_in(Some(&user_root), Some(&ext_root), None);
        assert_eq!(aux.len(), 1);
        assert_eq!(aux[0].id, "雾凇拼音 2026 [基础版]");
        assert_eq!(aux[0].label, "雾凇拼音");

        let codes = crate::code_schemes::list_in(Some(&user_root), Some(&ext_root), None);
        assert!(codes.iter().any(|c| c.id == "纯中文形码" && c.label == "纯中文形码"));

        let dirty_before = check_dirty_for(&user, &cfg);
        assert!(dirty_before.is_dirty());

        let summary = deploy_all(&user, &cfg).unwrap();
        assert_eq!(summary.compiled_schemes, 1);

        // 外部目录必须保持零污染（无 build/ 写入）
        assert!(!ext_root.join("雾凇拼音 2026 [基础版]/build").exists());
        assert!(!wrapper_inner.join("build").exists());

        // 编译产物必须全部归口在本地 user/schemes/<id>/build/
        let local_build = user_root.join("schemes/雾凇拼音 2026 [基础版]/build");
        assert!(local_build.join("lexicon.ym").is_file());
        assert!(local_build.join("deploy.manifest.json").is_file());
        assert!(!check_dirty_for(&user, &cfg).is_dirty());

        let _ = fs::remove_dir_all(&root);
    }
}
