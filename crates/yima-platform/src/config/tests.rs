//! 配置单键更新保留用户注释和无关字段，损坏输入不覆盖。
use super::Config;
use std::fs;

use crate::test_support::Scratch;

#[test]
fn single_setting_edit_keeps_the_rest_of_the_configuration() {
    let dirs = Scratch::new("config-edit");
    let path = dirs.0.join("config.toml");
    fs::write(
        &path,
        "# keep this header\n[general]\nlearning = true # edited value\nunknown = \"retained\" # retain comment\n",
    )
    .unwrap();
    Config::set_bool(&path, "general", "learning", false).unwrap();
    let source = fs::read_to_string(&path).unwrap();
    assert!(source.contains("# keep this header"));
    assert!(source.contains("learning = false # edited value"));
    assert!(source.contains("unknown = \"retained\" # retain comment"));
}

#[test]
fn refuses_to_rewrite_an_invalid_document() {
    let dirs = Scratch::new("config-invalid");
    let path = dirs.0.join("config.toml");
    let original = "[general\nlearning = !";
    fs::write(&path, original).unwrap();
    assert!(Config::set_bool(&path, "general", "learning", false).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
}

#[test]
fn arrays_and_scheme_switches_keep_inline_notes() {
    let dirs = Scratch::new("config-inline");
    let path = dirs.0.join("config.toml");
    fs::write(
        &path,
        "[general]\nscheme = \"pinyin\" # phonetic\ncode = \"off\" # shape\n[dictionaries]\ndisabled = [\"old\"] # dictionary list\n",
    )
    .unwrap();
    Config::set_array(&path, "dictionaries", "disabled", &["new"]).unwrap();
    Config::set_scheme_pair(&path, "none", "wubi86").unwrap();
    let source = fs::read_to_string(&path).unwrap();
    assert!(source.contains("disabled = [\"new\"] # dictionary list"));
    assert!(source.contains("scheme = \"none\" # phonetic"));
    assert!(source.contains("code = \"wubi86\" # shape"));
}

#[test]
fn settings_transaction_retains_comments_and_rejects_bad_edit_as_a_unit() {
    let dirs = Scratch::new("config-batch");
    let path = dirs.0.join("config.toml");
    fs::write(
        &path,
        "# header\n[general]\nlearning = true # keep comment\n[predict]\nenabled = true\nmodel = \"old\"\n[custom]\nextra = 42\n",
    )
    .unwrap();
    let edits = || {
        [
            ("general", "learning", false.into()),
            ("predict", "enabled", false.into()),
            ("predict", "model", "new".into()),
        ]
    };
    let config = Config::edit_and_load(&path, edits()).unwrap();
    assert!(!config.general.learning);
    assert!(!config.predict.enabled);
    assert_eq!(config.predict.model, "new");

    let saved = fs::read_to_string(&path).unwrap();
    assert!(saved.contains("# header"));
    assert!(saved.contains("learning = false # keep comment"));
    assert!(saved.contains("[custom]\nextra = 42"));

    let timestamp = fs::metadata(&path).unwrap().modified().unwrap();
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(&fs::metadata(&path).unwrap());
    Config::edit_and_load(&path, edits()).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), timestamp);
    #[cfg(unix)]
    assert_eq!(
        std::os::unix::fs::MetadataExt::ino(&fs::metadata(&path).unwrap()),
        inode
    );

    assert!(
        Config::edit_and_load(
            &path,
            [
                ("predict", "model", "should-not-save".into()),
                ("predict", "enabled", "invalid-bool".into())
            ],
        )
        .is_err()
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), saved);
}

#[test]
#[ignore = "调试设置保存的本机耗时，不作 CI 性能门禁"]
fn benchmark_config_transaction_on_ding_preset() {
    use std::time::Instant;

    let dirs = Scratch::new("config-batch-bench");
    let old = dirs.0.join("old.toml");
    let new = dirs.0.join("new.toml");
    Config::write_template_if_missing(&old).unwrap();
    fs::copy(&old, &new).unwrap();

    const RUNS: usize = 24;
    let make_edits = |value: bool| {
        [
            ("mode", "ding_set".into()),
            ("ding_category", "two_key".into()),
            ("ding_major_keys", "aeu".into()),
            ("ding_minor_keys", "bcd".into()),
            ("ding_pattern", "AUBB".into()),
            ("unique_auto_commit_len", 3_i64.into()),
            ("no_conflict_top", value.into()),
            ("forbid_minor_start", (!value).into()),
        ]
    };
    let started = Instant::now();
    for round in 0..RUNS {
        for (key, value) in make_edits(round % 2 == 0) {
            Config::set_value(&old, "code.yima", key, value).unwrap();
            Config::load(&old).unwrap();
        }
    }
    let old_time = started.elapsed();
    let started = Instant::now();
    for round in 0..RUNS {
        Config::edit_and_load(
            &new,
            make_edits(round % 2 == 0)
                .into_iter()
                .map(|(key, value)| ("code.yima", key, value)),
        )
        .unwrap();
    }
    let new_time = started.elapsed();
    assert_eq!(
        fs::read_to_string(old).unwrap(),
        fs::read_to_string(new).unwrap()
    );
    eprintln!("Ding preset, {RUNS} runs: previous={old_time:?}, atomic batch={new_time:?}");
}

#[test]
fn legacy_endpoint_editor_revokes_only_when_the_service_changes() {
    let path = std::env::temp_dir().join(format!("yima-model-consent-{}.toml", std::process::id()));
    std::fs::write(
        &path,
        r#"[predict]
enabled = true
translation_enabled = true
local_service_enabled = true
base_url = "http://localhost:11434/v1"
model = "sample"
"#,
    )
    .unwrap();
    Config::set_value(&path, "predict", "base_url", "http://localhost:11434/v1").unwrap();
    let old = Config::load(&path).unwrap();
    assert!(old.predict.prediction_allowed());
    assert!(old.predict.translation_allowed());

    Config::set_value(&path, "predict", "model", "replacement").unwrap();
    let new = Config::load(&path).unwrap();
    assert_eq!(new.predict.model, "replacement");
    assert!(
        !new.predict.enabled
            && !new.predict.translation_enabled
            && !new.predict.local_service_enabled
    );
    let _ = std::fs::remove_file(path);
}
