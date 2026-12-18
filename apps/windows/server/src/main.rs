//! Server 进程入口：读配置、装配 Engine、在命名管道上服务 TSF DLL。逻辑在库部分，这里只装配与启动。
//! release 编成 GUI 子系统（登录自启静默跑，日志走文件）；debug 保留控制台看 stderr。
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod panic_log;
#[cfg(windows)]
mod portable;
mod startup_dictionary;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use yima_core::Language;
use yima_platform::pronunciations::ENGLISH_PRONUNCIATIONS_FILE;
use yima_platform::{Config, ConfigError, LogLevel, UserDirs, resources};
use yima_windows_server::assembly::{glossary_file, learning_language};
use yima_windows_server::{
    AssemblySpec, LanguageModelFiles, Router, RouterConfig, ServerError, assembly, dispatch,
};

/// 用户数据目录 `%APPDATA%\Yima`。非 Windows 拿不到。
fn user_dir() -> Option<PathBuf> {
    yima_platform::dirs::user_dir()
}

fn config_path() -> Option<PathBuf> {
    yima_platform::dirs::config_path()
}

/// 首次启动把带说明的配置模板写到 `%APPDATA%\Yima\config.toml`（与 macOS 一致）；
/// 这时日志还没装好，结果交给 `main` 记。已有文件返回 `Ok(false)`。
fn write_config_template() -> Option<Result<bool, ConfigError>> {
    Some(Config::write_template_if_missing(&config_path()?))
}

/// 文件不存在按默认值；解析失败记错误退回默认。
fn load_config() -> Config {
    match config_path() {
        Some(path) => Config::load(&path).unwrap_or_else(|error| {
            tracing::error!(%error, path = %path.display(), "配置解析失败，用默认值");
            Config::default()
        }),
        None => Config::default(),
    }
}

/// 读密钥：工作目录 `.env`，再叠加 `%APPDATA%\Yima\.env`；不覆盖已有环境变量。
fn load_env() {
    let _ = dotenvy::dotenv();
    if let Some(env_file) = user_dir().map(|dir| dir.join(".env")) {
        let _ = dotenvy::from_path(&env_file);
    }
}

/// `<root>/data/generated/<name>`，不存在为 `None`。
fn generated(root: &Path, name: &str) -> Option<PathBuf> {
    yima_platform::resources::find_compatible_file(&root.join("data/generated").join(name))
}

/// `<root>/data/assets/<rel>` 优先，回落开发态 `<root>/assets/<rel>`。
fn asset(root: &Path, rel: &str) -> Option<PathBuf> {
    existing(root.join("data/assets").join(rel)).or_else(|| existing(root.join("assets").join(rel)))
}

fn existing(path: PathBuf) -> Option<PathBuf> {
    yima_platform::resources::find_compatible_file(&path)
}

fn sample_dict(root: &Path) -> PathBuf {
    asset(root, "sample/dict.tsv").unwrap_or_else(|| root.join("assets/sample/dict.tsv"))
}

/// 三个进程共用的日志目录 `%LOCALAPPDATA%\Yima\logs`（见 `yima_platform::dirs`），这里顺手建出来。
fn log_dir() -> Option<PathBuf> {
    let dir = yima_platform::dirs::log_dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// 级别按 `[general] log_level`（`RUST_LOG` 可覆盖），同时写 stderr 与按天滚动的文件（留 7 天）。
/// 返回的 guard 要活到进程结束，否则缓冲的日志不落盘。
fn init_logging(config: &Config) -> Option<tracing_appender::non_blocking::WorkerGuard> {
    use tracing_subscriber::fmt::writer::MakeWriterExt;
    let level = if config.general.log_level == LogLevel::Debug {
        "debug"
    } else {
        "info"
    };
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(level));
    match log_dir() {
        Some(dir) => {
            let built = tracing_appender::rolling::RollingFileAppender::builder()
                .rotation(tracing_appender::rolling::Rotation::DAILY)
                .filename_prefix("server")
                .filename_suffix("log")
                .max_log_files(7)
                .build(&dir)
                .or_else(|_| {
                    // OneDrive 同步锁或目录权限异常时退回系统临时目录，绝不 panic 导致启动闪退
                    let fallback = std::env::temp_dir().join("yima-logs");
                    let _ = std::fs::create_dir_all(&fallback);
                    tracing_appender::rolling::RollingFileAppender::builder()
                        .rotation(tracing_appender::rolling::Rotation::DAILY)
                        .filename_prefix("server")
                        .filename_suffix("log")
                        .max_log_files(7)
                        .build(&fallback)
                });
            match built {
                Ok(appender) => {
                    let (writer, guard) = tracing_appender::non_blocking(
                        yima_platform::logs::secrets::MaskingWriter::new(appender),
                    );
                    tracing_subscriber::fmt()
                        .with_env_filter(filter)
                        .with_ansi(false)
                        .with_writer(writer.and(std::io::stderr))
                        .init();
                    Some(guard)
                }
                Err(_) => {
                    tracing_subscriber::fmt().with_env_filter(filter).init();
                    None
                }
            }
        }
        None => {
            tracing_subscriber::fmt().with_env_filter(filter).init();
            None
        }
    }
}

/// 主题投稿用：把主题目录画成预览图写进它的 preview/，不起服务（主题仓库的 tools/preview.py 调它）。
fn theme_preview(dir: Option<String>) -> i32 {
    attach_parent_console();
    let Some(dir) = dir else {
        eprintln!(
            "用法：yima-server {} <主题目录>",
            yima_render::preview::FLAG
        );
        return 2;
    };
    #[cfg(windows)]
    let family_files = yima_render::system_fonts::family_files;
    #[cfg(not(windows))]
    let family_files = |_: &str| Vec::new();
    yima_render::preview::run(Path::new(&dir), family_files)
}

/// release 是 GUI 子系统，从 cmd / PowerShell 直接运行时没有标准输出：挂到父进程的控制台上。
/// 被管道调用（tools/preview.py）时已经有输出句柄，不动。
#[cfg(windows)]
fn attach_parent_console() {
    use windows::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
    };
    // SAFETY: 只查询与挂接本进程的控制台，不涉及内存
    unsafe {
        let has_stdout = GetStdHandle(STD_OUTPUT_HANDLE).is_ok_and(|handle| !handle.is_invalid());
        if !has_stdout {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

#[cfg(not(windows))]
fn attach_parent_console() {}

fn main() -> ExitCode {
    #[cfg(windows)]
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let wide = windows::core::HSTRING::from(dir.as_os_str());
        let _ = unsafe { windows::Win32::System::LibraryLoader::SetDllDirectoryW(&wide) };
    }
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    if raw_args.first().map(String::as_str) == Some(yima_render::preview::FLAG) {
        return ExitCode::from(u8::try_from(theme_preview(raw_args.get(1).cloned())).unwrap_or(1));
    }
    #[cfg(windows)]
    if let portable::PreRun::Exit(code) = portable::handle_startup(&raw_args) {
        return code;
    }
    load_env();

    // 尽早安装 panic hook，确保日志初始化或启动早期异常也能落盘排查
    panic_log::install();
    // 日志级别取自配置，所以先写模板、读配置，再装日志。
    let template = write_config_template();
    let config = load_config();
    let _log_guard = init_logging(&config);
    if raw_args.first().map(String::as_str) == Some("--deploy") {
        let Some(user) = yima_platform::dirs::user_dirs() else {
            tracing::error!("--deploy 失败：找不到用户数据目录");
            return ExitCode::FAILURE;
        };
        user.prepare();
        return match yima_platform::deploy::deploy_all(&user, &config) {
            Ok(summary) => {
                let _ = yima_platform::deploy::send_reload_binaries();
                tracing::info!(
                    schemes = summary.compiled_schemes,
                    symbols = summary.compiled_symbols,
                    tips = summary.compiled_tips,
                    entries = summary.total_entries,
                    "CLI --deploy 完成"
                );
                ExitCode::SUCCESS
            }
            Err(error) => {
                tracing::error!(%error, "CLI --deploy 失败");
                ExitCode::FAILURE
            }
        };
    }
    tracing::info!(pid = std::process::id(), "Server process started");
    #[cfg(windows)]
    let _instance = {
        let wait_restart = raw_args.iter().any(|a| a == "--restart-wait");
        let retries = if wait_restart { 30 } else { 1 };
        let mut acquired = None;
        for attempt in 0..retries {
            if let Some(inst) = yima_windows_server::ipc::instance::Instance::acquire() {
                acquired = Some(inst);
                break;
            }
            if attempt + 1 < retries {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        let Some(inst) = acquired else {
            tracing::info!("another yima-server is already running, exiting");
            return ExitCode::SUCCESS;
        };
        inst
    };
    match template {
        Some(Ok(true)) => tracing::info!("config template written"),
        Some(Err(error)) => tracing::warn!(%error, "failed to write config template"),
        _ => {}
    }
    let language = learning_language(&config);
    // 装机布局与 exe 同级，开发布局是仓库 `ime/`；都找不到回落工作目录。
    let root = resources::bundled_root().unwrap_or_else(|| PathBuf::from("."));
    let override_dict = std::env::var_os("YIMA_DICT").map(PathBuf::from);
    let sample = sample_dict(&root);
    let user = yima_platform::dirs::user_dirs();
    if let Some(user) = &user {
        user.prepare();
    }
    let downloads = user.as_ref().map(UserDirs::downloads);
    let glossary_path = language.and_then(|language| {
        std::env::var_os("YIMA_GLOSSARY")
            .map(PathBuf::from)
            .or_else(|| glossary_file(&root, downloads.as_deref(), language))
            .filter(|path| path.is_file())
    });
    let glossary = language.zip(glossary_path);
    let bundled_dicts_dir = Some(root.join("data/generated/dicts")).filter(|dir| dir.is_dir());
    let bundled_codes_dir = Some(root.join("data/generated/codes")).filter(|dir| dir.is_dir());
    let mut spec = AssemblySpec {
        glossary: glossary.clone(),
        english_glossary: if config.general.english_in_chinese || language.is_some() {
            glossary_file(&root, downloads.as_deref(), Language::Chinese)
        } else {
            None
        },
        english: generated(&root, "english.qj"),
        english_ipa: if config.general.show_english_pronunciation
            || config.shortcut.pronounce.is_some()
        {
            generated(&root, ENGLISH_PRONUNCIATIONS_FILE)
        } else {
            None
        },
        emoji: ["emoji-zh.tsv", "emoji-en.tsv"]
            .into_iter()
            .filter_map(|name| asset(&root, &format!("emoji/{name}")))
            .collect(),
        language_model: LanguageModelFiles::find(&root.join("data/generated")),
        bundled_dicts_dir: bundled_dicts_dir.clone(),
        dictionaries: config.dictionaries.clone(),
        bundled_codes_dir: bundled_codes_dir.clone(),
        bundled_schemes_dir: dispatch::find_bundled_schemes(&root),
        aux_code: config.aux_code.clone(),
        user: user.clone(),
        input_log: config.general.input_log,
        ..AssemblySpec::new(&sample)
    };
    let (mut engine, dict) = match startup_dictionary::load(
        &root.join("data/generated"),
        override_dict,
        sample,
        |path, require_binary| {
            spec.dict = path.to_owned();
            spec.require_binary_dictionary = require_binary;
            assembly::assemble(&spec)
        },
        |path, error| {
            if matches!(error, ServerError::Dictionary(_)) {
                tracing::warn!(%error, dictionary = %path.display(), "dictionary unreadable; trying next");
                true
            } else {
                false
            }
        },
    ) {
        Ok(result) => result,
        Err(error) => {
            tracing::error!(%error, "could not assemble input engine");
            return ExitCode::FAILURE;
        }
    };
    engine.set_rime_punctuation(&config.general.rime_punctuation);
    engine.set_fuzzy(config.fuzzy.clone());
    // Windows 端此前漏装 custom_phrases（macOS 端 apply_config 有）；失败只记日志不阻塞启动
    if let Err(error) = engine.set_custom_phrases(config.custom_phrases.clone()) {
        tracing::warn!(%error, "custom phrase config not applied");
    }
    // 拼音侧与形码侧在 `configure_schemes` 里一起装配（双拼 / 注音 / 混输都在那）
    engine.set_traditional(config.general.traditional());
    engine.set_learning(config.general.learning);
    engine.set_auto_phrase(config.auto_phrase.enabled, config.auto_phrase.max_chars);
    engine.set_mode_keys(config.shortcut.mode);
    engine.set_aux_mode(config.general.aux_code_mode());
    let aux_key = if !config.aux_code.separator.trim().is_empty() {
        config.aux_code.separator_char()
    } else {
        config.general.aux_code_key()
    };
    engine.set_aux_code_key(aux_key, config.general.page_keys());
    engine.set_aux_gather_key(
        config.general.aux_code_gather_key(),
        config.general.page_keys(),
    );
    engine.set_aux_keep_empty(config.general.aux_code_keep_empty);
    engine.set_aux_enabled(config.aux_code.enabled);
    engine.set_phrase_aux_enabled(config.general.phrase_aux_enabled);
    engine.set_aux_alphabet(&config.aux_code.alphabet);
    engine.set_aux_show(config.general.aux_code_show);
    engine.set_aux_weighting(config.general.aux_code_weighting);
    engine.set_show_tones(config.general.show_tones);
    engine.set_u_mode_stroke_hint(config.general.u_mode_stroke_hint);
    // v 模式的 `cb` 读系统剪贴板；读不到文本时 `cb` 原样当普通参数
    engine.set_clipboard_source(std::sync::Arc::new(
        crate::dispatch::clipboard_source::SystemClipboard::system(),
    ));
    engine.set_v_mode_clipboard_cb(config.general.v_mode_clipboard_cb);
    engine.set_calendar_shortcuts_first(config.general.calendar_shortcuts_first);
    engine.set_chinese_first(config.general.chinese_first);
    engine.set_spelling_correction(config.general.spelling_correction);
    yima_platform::apply_spelling_rules(&mut engine, &config);
    engine.set_zero_initial_abbreviation(config.general.zero_initial_abbreviation);
    engine.set_emoji_limit(usize::from(config.general.emoji.get()));
    engine.set_kaomoji_limit(usize::from(config.general.kaomoji.get()));
    engine.set_symbol_limit(usize::from(config.general.symbols.get()));
    engine.set_english_in_chinese(config.general.english_in_chinese);
    engine.set_show_english_pronunciation(config.general.show_english_pronunciation);
    engine.set_english_max_in_chinese(config.general.english_max_in_chinese());
    engine.set_english_min_position(config.general.english_min_position());
    engine.set_shift_letter_compose(config.general.shift_letter.compose());
    engine.set_auto_space(config.general.auto_space);
    engine.set_half_width_symbols(&config.general.half_width_symbols);
    engine.set_letter_guide_runv(config.general.letter_guide_runv);
    engine.set_symbol_guide_key(config.general.symbol_guide_key());
    engine.set_stats_enabled(config.general.stats_enabled);
    engine.set_shuangpin_raw_preedit(config.general.shuangpin_raw_preedit);
    engine.set_shuangpin_raw_window(config.general.shuangpin_raw_window);
    engine.set_shuangpin_full_pinyin(config.general.shuangpin_full_pinyin);
    engine.set_hold_selections(config.general.hold_selections);
    engine.set_delimiter_single_char_first(config.general.delimiter_single_char_first_mode());
    engine.set_auto_word_mode(config.general.auto_word_mode_value());
    engine.set_user_word_code_rule(config.general.user_word_code_rule_value());
    engine.set_user_word_priority_top(config.super_comment.priority_top());
    if let Some(user_dirs) = &user {
        let schemes_dir = user_dirs.root().join("schemes");
        let scope = config.shortcode_scope();
        config.apply_shortcodes(&mut engine, user_dirs.root());
        engine.apply_prepared_symbol_guide(yima_core::PreparedSymbolGuide::load_for_scheme(
            &schemes_dir,
            &scope,
        ));
        engine.reload_semicolon_phrases_dir(&schemes_dir, &scope);
    }
    engine.set_tips_enabled(config.super_tips.enabled);
    engine.set_reverse_settings(config.reverse_lookup.to_core_settings());
    engine.set_context_memory(config.model.context_memory_seconds);
    engine.set_scene_global_fallback(config.model.scene_global_fallback);
    engine.log_session(env!("CARGO_PKG_VERSION"), "windows");
    let usage_path = user
        .as_ref()
        .map(|user| user.records().join(yima_predict::API_USAGE_FILE));
    yima_windows_server::clipboard_process::sync(config.clipboard.enabled);
    dispatch::attach_cloud(&mut engine, &config.predict, usage_path);
    let router_config = RouterConfig::from(&config);
    let mut router = Router::new(engine, router_config.clone());
    if config.general.double_shift_input == yima_platform::ThirdInputMethod::Vietnamese {
        let vietnamese_words = generated(&root, "vietnamese.qj").and_then(|path| {
            match yima_dictionary::WordList::from_path(&path) {
                Ok(words) => Some(words),
                Err(error) => {
                    tracing::warn!(%error, path = %path.display(), "vietnamese word list unreadable");
                    None
                }
            }
        });
        router.set_vietnamese_words(vietnamese_words);
        let vietnamese_glossary = generated(&root, "vietnamese-chinese.qj").and_then(|path| {
            match yima_translate::Glossary::from_path(Language::Chinese, &path) {
                Ok(bundled) => {
                    let personal = user.as_ref().map_or_else(
                        || yima_translate::PersonalGlossary::in_memory(Language::Chinese),
                        |user| {
                            yima_translate::PersonalGlossary::open(
                                Language::Chinese,
                                user.learning().join("user-glossary-input-vi-zh.tsv"),
                            )
                        },
                    );
                    Some(yima_translate::LayeredTranslator::new(
                        bundled, personal,
                    ))
                }
                Err(error) => {
                    tracing::warn!(%error, path = %path.display(), "vietnamese-chinese glossary unreadable");
                    None
                }
            }
        });
        router.set_vietnamese_glossary(vietnamese_glossary);
    }
    router.set_bundled_reverse(dispatch::find_bundled_reverse(&root));
    router.configure_schemes(&config, dispatch::find_bundled_schemes(&root));
    router.configure_local_model(
        dispatch::ModelDirs {
            downloaded: user.as_ref().map(UserDirs::models),
            bundled_root: root.clone(),
        },
        &config.model,
    );
    if let Some(path) = config_path() {
        router.watch_config(
            &config,
            path,
            root.clone(),
            dispatch::DataDirs {
                user: user.clone(),
                bundled_dicts: bundled_dicts_dir,
                bundled_codes: bundled_codes_dir,
                bundled_schemes: dispatch::find_bundled_schemes(&root),
            },
        );
    }
    tracing::info!(
        dict = %dict.display(),
        glossary = glossary.as_ref().map(|(_, p)| p.display().to_string()).unwrap_or_default(),
        language = language.map_or("off", |l| l.code()),
        page_size = router_config.page_size,
        page_keys = %format!("{}{}", router_config.page_keys.0, router_config.page_keys.1),
        highlight_keys = router_config.highlight_keys.key(),
        layout = router_config.layout.key(),
        appearance = router_config.appearance.key(),
        scheme = %router.scheme_name(),
        fuzzy = config.fuzzy.any(),
        cloud = config.predict.enabled,
        model = config.model.name.key(),
        model_enabled = config.model.enabled,
        sessions = router.session_count(),
        "Yima Windows Server engine initialized"
    );

    #[cfg(windows)]
    if let Some(mb) = working_set_mb() {
        tracing::info!(mb, "process working set");
    }

    let hook_mode = raw_args.iter().any(|a| a == "--hook-mode");
    let code = serve(router, hook_mode);
    tracing::info!(pid = std::process::id(), ?code, "Server process stopped");
    code
}

/// 当前进程的工作集（MB），启动后记一条，方便对内存账。
#[cfg(windows)]
fn working_set_mb() -> Option<u64> {
    use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    unsafe {
        K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb)
            .as_bool()
            .then_some((counters.WorkingSetSize / (1024 * 1024)) as u64)
    }
}

/// 日志目录 `%LOCALAPPDATA%\Yima\logs` 给 AppContainer 应用（任务栏搜索 / 设置）写权限：
/// 那些进程里的 DLL 默认写不了用户目录，出了问题连日志都没有。失败只记警告。
#[cfg(windows)]
fn grant_appcontainer_log_access() {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Some(dir) = log_dir() else {
        return;
    };
    // S-1-15-2-1 = ALL APPLICATION PACKAGES，S-1-15-2-2 = ALL RESTRICTED APPLICATION PACKAGES。
    let status = std::process::Command::new("icacls")
        .arg(&dir)
        .args(["/grant", "*S-1-15-2-1:(OI)(CI)M"])
        .args(["/grant", "*S-1-15-2-2:(OI)(CI)M"])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    match status {
        Ok(status) if status.success() => {}
        Ok(status) => tracing::warn!(%status, "给 AppContainer 授权日志目录失败"),
        Err(error) => tracing::warn!(%error, "跑 icacls 失败"),
    }
}

#[cfg(windows)]
#[path = "../../lifecycle_events.rs"]
mod lifecycle_events;

/// 起 UI 线程作为候选窗口 / 状态条的输出端（失败退化为不画），再在命名管道上服务到进程结束。
#[cfg(windows)]
fn serve(mut router: Router, hook_mode: bool) -> ExitCode {
    use lifecycle_events::{ServiceId, Signal};
    use windows::Win32::System::Threading::GetCurrentProcess;
    use yima_platform::pipe::{LEGACY_PIPE_NAME, UserSid, pipe_name};
    use yima_windows_server::ipc::{Work, pipe};
    use yima_windows_server::ui::UiHandle;

    let signal = if hook_mode { Signal::Hook } else { Signal::Tsf };
    let lifecycle = ServiceId::read(std::process::id(), unsafe { GetCurrentProcess() })
        .and_then(|id| Ok((id.create(signal)?, id.create(Signal::Stop)?)));
    let (ready, stop) = match lifecycle {
        Ok(events) => events,
        Err(error) => {
            tracing::error!(%error, "Cannot create service lifecycle events");
            return ExitCode::FAILURE;
        }
    };
    if !hook_mode && yima_platform::dirs::portable_root().is_none() {
        grant_appcontainer_log_access();
    }
    // 工人循环的活：各连接的消息 + 状态条、候选窗、符号面板上的操作（UI 线程投进来）。
    let (work_tx, work_rx) = std::sync::mpsc::channel::<Work>();
    let status_events = work_tx.clone();
    let on_status = std::sync::Arc::new(move |event| {
        let _ = status_events.send(Work::Status(event));
    });
    let clicks = work_tx.clone();
    let on_click = Box::new(move |mouse| {
        let _ = clicks.send(Work::Click(mouse));
    });
    let panel_events = work_tx.clone();
    let on_panel = Box::new(move |hit| {
        let _ = panel_events.send(Work::Panel(hit));
    });
    match UiHandle::spawn(on_status, on_click, on_panel) {
        Ok(ui) => {
            router.set_candidate_sink(Box::new(ui.clone()));
            router.set_status_sink(Box::new(ui));
        }
        Err(error) => {
            tracing::error!(%error, "UI thread failed to start, no candidate window or status bar")
        }
    }
    let hook_ready = if hook_mode {
        tracing::info!("Starting in no-admin temporary hook mode");
        router.set_hook_without_inline_host();
        let shortcuts = yima_windows_server::hook::HookShortcuts::from_router(&router);
        match yima_windows_server::hook::spawn(work_tx.clone(), shortcuts) {
            Ok(ready) => Some(ready),
            Err(error) => {
                tracing::error!(%error, "Cannot start Hook threads");
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };
    let name = match UserSid::current().and_then(|me| pipe_name(&me)) {
        Ok(name) => name,
        Err(error) => {
            tracing::error!(%error, "Cannot derive the named pipe name from the user token");
            return ExitCode::FAILURE;
        }
    };
    let legacy = Some(LEGACY_PIPE_NAME);
    let stop_tx = work_tx.clone();
    let _stop_waiter = std::thread::Builder::new()
        .name("yima-stop-wait".into())
        .spawn(move || {
            stop.wait();
            if hook_mode {
                yima_windows_server::hook::begin_shutdown();
            }
            let _ = stop_tx.send(Work::Stop);
        });
    let mut announced = false;
    let mut hook_installed = false;
    let lifecycle = || {
        if let Some(rx) = &hook_ready {
            match rx.try_recv() {
                Ok(()) => hook_installed = true,
                Err(std::sync::mpsc::TryRecvError::Empty) if !hook_installed => return Ok(false),
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    return Err(std::io::Error::other("keyboard Hook failed to install"));
                }
            }
        }
        if !announced {
            ready.signal()?;
            announced = true;
        }
        Ok(true)
    };
    if let Err(error) = pipe::serve_pipe(&name, legacy, &mut router, work_tx, work_rx, lifecycle) {
        tracing::error!(%error, "Named pipe service stopped");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(not(windows))]
fn serve(_router: Router, _hook_mode: bool) -> ExitCode {
    tracing::warn!("命名管道传输仅 Windows 提供；本平台只装配 Engine 供测试");
    ExitCode::SUCCESS
}
