//! 配置热加载记的状态。

use std::path::PathBuf;
use std::sync::{Arc, Mutex, atomic::AtomicBool, mpsc};
use std::time::{Instant, SystemTime};

use yima_core::Language;
use yima_dictionary::Dictionary;
use yima_platform::code_tables::AuxCodeSources;
use yima_platform::{
    AuxCodeConfig, DictionariesConfig, UpdateConfig, UserDirs, WebDavConfig, extra_dictionaries,
};
use yima_predict::PredictConfig;
use yima_translate::DOWNLOADED_DIR;

/// 随包与用户数据目录：启动与热加载用的是同一批（词库、码表）。
/// 分开传参数会越传越长，且热加载与原路径不一致时找不到文件。
#[derive(Debug, Clone, Default)]
pub struct DataDirs {
    /// 用户数据（分类见 `UserDirs`）；没有就都只在内存。
    pub user: Option<UserDirs>,

    /// 随包领域词库目录。
    pub bundled_dicts: Option<PathBuf>,

    /// 随包辅码码表目录（随包根 `data/generated/codes/`，与 `dicts/` 并列）。
    pub bundled_codes: Option<PathBuf>,

    /// 随包方案目录（辅码方案在这里与用户的 `custom\schemes\` 里找）。
    pub bundled_schemes: Option<PathBuf>,
}

type SymbolFiles = Option<yima_core::SymbolFileSnapshot>;

pub(super) struct SymbolProbe {
    pub(super) files: SymbolFiles,
    pub(super) guide: Option<yima_core::PreparedSymbolGuide>,
    pub(super) punctuation: Option<yima_core::punctuation::RimePunctuation>,
    pub(super) punctuation_watcher: yima_core::SharedPunctuationWatcher,
    pub(super) semicolon_files: SymbolFiles,
    pub(super) semicolon_changed: bool,
}

pub(super) struct SymbolWatchJob {
    pub(super) dirs: DataDirs,
    pub(super) previous: SymbolFiles,
    pub(super) previous_semicolon: SymbolFiles,
    pub(super) scope: String,
    pub(super) recompiler: Arc<
        Mutex<(
            yima_core::SharedSymbolRecompiler,
            yima_core::SharedSymbolRecompiler,
        )>,
    >,
    pub(super) punctuation_watcher: yima_core::SharedPunctuationWatcher,
    pub(super) reply: mpsc::SyncSender<SymbolProbe>,
}

/// 常驻后台符号监听线程：按需唤醒，避免每秒创建/销毁线程。
#[derive(Default)]
pub(super) struct SymbolWatchWorker {
    sender: Option<mpsc::SyncSender<SymbolWatchJob>>,
}

impl SymbolWatchWorker {
    pub(super) fn submit(&mut self, job: SymbolWatchJob) -> bool {
        if let Some(tx) = &self.sender {
            match tx.try_send(job) {
                Ok(()) => return true,
                Err(mpsc::TrySendError::Full(_)) => return false,
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    self.sender = None;
                    return false;
                }
            }
        }
        let (tx, rx) = mpsc::sync_channel::<SymbolWatchJob>(2);
        let Ok(_) = std::thread::Builder::new()
            .name("yima-symbol-watch".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    let Some(user) = &job.dirs.user else {
                        continue;
                    };
                    let schemes = user.root().join("schemes");
                    let mut punctuation_watcher = job.punctuation_watcher;
                    let punctuation = punctuation_watcher.refresh(&schemes).unwrap_or_else(|error| {
                        tracing::debug!(%error, "Punctuation file refresh failed; keeping the current rules");
                        None
                    });
                    let (global, scoped) = {
                        let mut pair = job
                            .recompiler
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        (
                            pair.0.refresh(&schemes),
                            pair.1.refresh_for_scheme(&schemes, &job.scope),
                        )
                    };
                    let refresh = [global, scoped]
                        .into_iter()
                        .try_fold(false, |any, result| result.map(|rebuilt| any || rebuilt));
                    if refresh
                        .as_ref()
                        .is_err_and(|error| error.kind() == std::io::ErrorKind::WouldBlock)
                    {
                        let _ = job.reply.send(SymbolProbe {
                            files: job.previous,
                            guide: None,
                            punctuation,
                            punctuation_watcher,
                            semicolon_files: job.previous_semicolon,
                            semicolon_changed: false,
                        });
                        continue;
                    }
                    let current = job.dirs.symbol_snapshot(&job.scope);
                    let semicolon_current = job.dirs.semicolon_snapshot(&job.scope);
                    let semicolon_changed = semicolon_current != job.previous_semicolon;
                    let prepared = match refresh {
                        Ok(rebuilt) if rebuilt || current != job.previous => {
                            Some(yima_core::PreparedSymbolGuide::load_for_scheme(
                                &schemes,
                                &job.scope,
                            ))
                        }
                        Ok(_) => None,
                        Err(error) => {
                            tracing::debug!(%error, "Shared symbol refresh failed; keeping the current table");
                            None
                        }
                    };
                    let _ = job.reply.send(SymbolProbe {
                        files: current,
                        guide: prepared,
                        punctuation,
                        punctuation_watcher,
                        semicolon_files: semicolon_current,
                        semicolon_changed,
                    });
                }
            })
        else {
            return false;
        };
        let sent = tx.try_send(job).is_ok();
        self.sender = Some(tx);
        sent
    }
}

impl DataDirs {
    /// 观察共用目录和旧位置；读取与摘要计算由后台线程执行。
    pub(super) fn symbol_snapshot(&self, scope: &str) -> SymbolFiles {
        let user = self.user.as_ref()?;
        Some(yima_core::symbol_files_for_scheme(
            &user.root().join("schemes"),
            scope,
        ))
    }

    pub(super) fn semicolon_snapshot(&self, scope: &str) -> SymbolFiles {
        let user = self.user.as_ref()?;
        Some(yima_core::semicolon_file_snapshot(
            &user.root().join("schemes"),
            scope,
        ))
    }

    /// 辅码码表从哪几处找。
    pub(in crate::dispatch) fn aux_sources(&self) -> AuxCodeSources {
        AuxCodeSources {
            bundled_codes: self.bundled_codes.clone(),
            user_codes: self.user.as_ref().map(UserDirs::code_tables),
            bundled_schemes: self.bundled_schemes.clone(),
            user_dir: self.user.as_ref().map(UserDirs::custom),
        }
    }

    /// 学习数据目录（个人释义表在这里）。
    pub(super) fn learning(&self) -> Option<PathBuf> {
        self.user.as_ref().map(UserDirs::learning)
    }

    /// 下载目录（释义表在它的 `glossaries\` 里）。
    pub(super) fn downloads(&self) -> Option<PathBuf> {
        self.user.as_ref().map(UserDirs::downloads)
    }

    /// 附加词库：导入的与下载的。
    pub(super) fn extra_dict_dirs(&self) -> Vec<PathBuf> {
        self.user
            .as_ref()
            .map(UserDirs::extra_dict_dirs)
            .into_iter()
            .flatten()
            .collect()
    }

    /// `downloads\glossaries\`（设置页下载的释义表）的同一份快照；没有用户目录为空。
    pub(super) fn glossary_snapshot(&self) -> Vec<(PathBuf, Option<SystemTime>, u64)> {
        self.downloads()
            .map(|dir| extra_dictionaries::snapshot(&dir.join(DOWNLOADED_DIR)))
            .unwrap_or_default()
    }

    /// 附加词库（导入的与下载的）的同一份快照；没有用户目录为空。
    pub(super) fn dict_snapshot(&self) -> Vec<(PathBuf, Option<SystemTime>, u64)> {
        self.extra_dict_dirs()
            .iter()
            .flat_map(|dir| extra_dictionaries::snapshot(dir))
            .collect()
    }
}

/// 热加载状态。
pub(crate) struct ConfigReload {
    /// `config.toml` 路径。
    pub(in crate::dispatch) config_path: PathBuf,

    /// 上次看文件的时间（节流用）。
    pub(super) last_check: Instant,

    /// 随包数据根目录（释义表在 `data/generated` 下）。
    pub(super) root: PathBuf,

    /// 随包与用户数据目录。
    pub(in crate::dispatch) dirs: DataDirs,

    pub(super) symbol_files: SymbolFiles,
    pub(super) semicolon_files: SymbolFiles,

    /// 符号重编只在后台线程使用；跨轮询保留已判定的 YAML 内容。
    pub(super) symbol_recompiler: Arc<
        Mutex<(
            yima_core::SharedSymbolRecompiler,
            yima_core::SharedSymbolRecompiler,
        )>,
    >,

    pub(super) symbol_probe: Option<mpsc::Receiver<SymbolProbe>>,
    pub(super) symbol_worker: SymbolWatchWorker,
    pub(super) punctuation_watcher: yima_core::SharedPunctuationWatcher,

    /// 上次看到的形码词库快照：变了就按当前配置重装形码方案。
    pub(super) shortcode_scope: String,

    pub(super) shortcode_stamp: Option<yima_core::ShortcodeStamp>,

    pub(in crate::dispatch) scheme_sources: super::SchemeSources,
    pub(in crate::dispatch) applied_scheme_config: yima_platform::Config,

    /// `user/schemes/` 下 Super Tips 文件摘要，未变时跳过重解析。
    pub(super) tips_stamp: u64,

    /// 上次看到的 mtime。
    pub(in crate::dispatch) last_mtime: Option<SystemTime>,

    /// 已应用的 `[predict]`。
    pub(super) applied_predict: PredictConfig,

    /// 已应用的 `[dictionaries]`。
    pub(super) applied_dictionaries: DictionariesConfig,

    /// 已应用的 `[aux_code]`。
    pub(super) applied_aux_code: AuxCodeConfig,

    /// 已应用的静态三元语言模型策略与 `.gram` 目录。
    pub(super) applied_static_lm: String,
    pub(super) applied_octagram_dir: String,

    /// 已应用的学习语言（`None` 为关）。
    pub(super) applied_language: Option<Language>,

    /// 最近加载的用户词库文件快照（路径、修改时间、长度）。
    pub(super) dictionary_files: Vec<(PathBuf, Option<SystemTime>, u64)>,

    /// 最近看到的下载释义表快照：设置页装上新表不改配置，靠它发现并重装。
    pub(super) glossary_files: Vec<(PathBuf, Option<SystemTime>, u64)>,

    /// 当前的 `[update]`。
    pub(super) update: UpdateConfig,

    /// 检查更新：结果写进 `cache\update.json`，设置程序的「关于」页读它；拿不到用户目录时没有。
    pub(super) updates: Option<yima_update::Checker>,

    /// 当前的 `[webdav]` 定时同步配置与上次同步时间戳、并发防重入标记。
    pub(in crate::dispatch) webdav: WebDavConfig,
    pub(super) last_webdav_sync: Instant,
    pub(super) webdav_busy: Arc<AtomicBool>,

    /// 当前是否挂载了方案级 `dicts` 附加词库：切换方案或配置改动时用于还原基础附加词库。
    pub(in crate::dispatch) scheme_dicts_active: bool,
}

impl ConfigReload {
    /// 按上次有效配置装配词库，不把用户目录中的学习数据当作词库。
    pub(in crate::dispatch) fn load_dictionaries(&self) -> Vec<Dictionary> {
        let user_dicts = self.dirs.extra_dict_dirs();
        let user_dicts: Vec<&std::path::Path> = user_dicts.iter().map(PathBuf::as_path).collect();
        let dictionaries = extra_dictionaries::load(
            self.dirs.bundled_dicts.as_deref(),
            &user_dicts,
            &self.applied_dictionaries,
        );
        tracing::info!(count = dictionaries.len(), "附加词库已热重装");
        dictionaries
    }
}
