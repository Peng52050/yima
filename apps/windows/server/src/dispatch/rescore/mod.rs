//! 本地整句模型（与 macOS 壳的 `host/model.rs` 对齐）：后台加载、停键后请求重排、结果到了重画当前页。
//!
//! 按键回调里永远只跑词级模型；模型的意见在停键 30 毫秒后请求、几十毫秒后到，只换候选窗口里的整句候选，
//! 用户翻过页或动过高亮就不打扰。前文优先用应用里光标前的文字（DLL 起组句时随 `ClientMessage::Surrounding` 送来），没有退回本会话历史。
//! 节拍由工人循环驱动：[`Router::next_tick`] 说下次多久来一次 [`Router::tick`]；DLL 组句期间每 80 ms 的 `Poll` 也顺带 tick。
//! 找模型在 [`models`]，加载在 [`loader`]，进行态在 [`state`]。

mod loader;
mod models;
mod state;

use std::time::{Duration, Instant};

use yima_core::{CandidateLayout, ChoiceTier};
use yima_platform::LocalModelConfig;
use yima_platform::protocol::SessionId;

pub(crate) use self::loader::ModelLoader;
use self::loader::{Loaded, LoadedModel};
pub use self::models::{ModelDirs, find_model};
pub(crate) use self::state::RescoreState;
use super::Router;
use super::composed::{Composed, marked_parts};

impl Router {
    /// 启动时：记下去哪找模型，按 `[model] enabled` 决定要不要加载。
    pub fn configure_local_model(&mut self, dirs: ModelDirs, config: &LocalModelConfig) {
        self.model_dirs = dirs;
        self.applied_model = config.clone();
        self.applied_model_stamp = self.model_dirs.stamp(config);
        self.rescore.configure(
            config.normalized_trigger_mode(),
            config.pause_delay_ms,
            config.timeout_ms,
        );
        self.apply_choice_tier();
        if config.enabled {
            self.load_local_model();
        }
    }

    /// 热加载：开关、选的模型、知意版本或模型目录文件快照变了就重载 / 卸载，档位与调度参数每次都套。
    pub(super) fn apply_model_config(&mut self, config: &LocalModelConfig) {
        yima_neural::set_inference_threads(config.effective_threads());
        let stamp = self.model_dirs.stamp(config);
        let changed =
            !config.loads_same_model(&self.applied_model) || stamp != self.applied_model_stamp;
        let context_changed = config.max_context_chars != self.applied_model.max_context_chars;
        self.applied_model = config.clone();
        self.applied_model_stamp = stamp;
        self.rescore.configure(
            config.normalized_trigger_mode(),
            config.pause_delay_ms,
            config.timeout_ms,
        );
        self.apply_choice_tier();
        if context_changed && (!self.surrounding_before.is_empty() || config.max_context_chars == 0)
        {
            let context = self.rescoring_context_for(&self.surrounding_before);
            self.engine.set_rescoring_context(context);
        }
        if !changed {
            return;
        }
        self.unload_local_model();
        if config.enabled {
            self.load_local_model();
        }
    }

    /// 空闲轮询时看当前启用模型的目录文件有没有原地更新；变了就卸载重装。
    pub(super) fn reload_model_if_files_changed(&mut self) {
        if !self.applied_model.enabled {
            return;
        }
        let stamp = self.model_dirs.stamp(&self.applied_model);
        if stamp == self.applied_model_stamp {
            return;
        }
        self.applied_model_stamp = stamp;
        self.unload_local_model();
        self.load_local_model();
    }

    fn apply_choice_tier(&mut self) {
        if self.rescore.is_hybrid() {
            self.engine.set_choice_tier(ChoiceTier::Saver);
            return;
        }
        let (on_battery, low_power) = windows_power_state();
        self.engine
            .set_choice_tier(self.applied_model.zhiyi_tier.resolve(on_battery, low_power));
    }

    /// 纯形码不加载模型；切换回支持模型的方案时按设置恢复。
    pub(super) fn sync_scheme_local_model(&mut self) {
        if self.engine.uses_shape_only() {
            self.unload_local_model();
        } else if self.applied_model.enabled {
            self.load_local_model();
        }
    }

    /// 在后台线程加载选的模型；没有模型文件就什么都不做。
    fn load_local_model(&mut self) {
        if self.engine.uses_shape_only()
            || self.model_loader.is_some()
            || self.engine.has_sentence_scorer()
            || self.engine.has_choice_model()
        {
            return;
        }
        let Some(files) = self.model_dirs.resolve(&self.applied_model) else {
            tracing::info!("没有本地模型文件，不重排");
            return;
        };
        self.model_loader = ModelLoader::spawn(files, &self.applied_model);
    }

    /// 卸掉模型（配置关掉或换了模型）；立即置位取消令牌并释放句柄。
    fn unload_local_model(&mut self) {
        if let Some(loader) = self.model_loader.take() {
            loader.cancel();
        }
        self.engine.set_async_sentence_scorer(None);
        self.engine.set_choice_model(None);
        self.rescore.stop();
        yima_neural::release_inference_pool();
    }

    /// 加载线程有结果了就接到 Engine 上；每次按键 / tick 顺手看一眼，不阻塞。
    pub(super) fn attach_loaded_model(&mut self) {
        let Some(loader) = &self.model_loader else {
            return;
        };
        match loader.poll() {
            Loaded::Pending => {}
            Loaded::Done(result) => {
                match result {
                    Ok(loaded) => {
                        match loaded {
                            LoadedModel::Sentence(scorer) => {
                                self.engine.set_async_sentence_scorer(Some(scorer));
                            }
                            LoadedModel::Choice(model) => {
                                self.engine.set_choice_model(Some(model));
                            }
                        }
                        // 模型上线了：日志里补一条会话信息，之后的条目知道重排开着
                        self.engine
                            .log_session(env!("CARGO_PKG_VERSION"), "windows");
                    }
                    Err(error) => tracing::warn!(%error, "本地模型加载失败，不重排"),
                }
                self.model_loader = None;
            }
            Loaded::Gone => self.model_loader = None,
        }
    }

    /// 后台模型交了结果就调 `wake`（往工人循环投一条 [`crate::ipc::Work::Wake`]），收结果不必等轮询那一拍。
    pub fn set_rescoring_wake(&self, wake: yima_core::Wake) {
        self.engine.set_rescoring_wake(Some(wake));
    }

    /// 组句结束：什么都不等了；应用前文也作废（下一段组句 DLL 会再送）。
    pub(super) fn stop_rescoring(&mut self) {
        self.rescore.stop();
        self.engine.cancel_rescoring();
        self.apply_choice_tier();
        self.surrounding_before.clear();
        self.engine.set_rescoring_context(None);
    }

    /// 按 `[model] max_context_chars` 裁剪传给本地模型的前文（不传给云联想）。
    fn rescoring_context_for(&self, text: &str) -> Option<String> {
        let limit = self.applied_model.max_context_chars;
        if limit == 0 {
            return Some(String::new());
        }
        if text.is_empty() {
            return None;
        }
        Some(take_last_chars(text, limit))
    }

    /// DLL 送来聚焦会话的光标前文：给 Engine 当前文，缓存里按旧前文记的「要打分的」作废，重新攒一次并重新计时。
    /// 组句已经结束 / 不是聚焦会话的丢掉。
    pub(super) fn set_surrounding(&mut self, session: SessionId, text: String) {
        if self.focused != Some(session) || self.engine.composition().is_empty() {
            return;
        }
        self.surrounding_before = text;
        let context = self.rescoring_context_for(&self.surrounding_before);
        self.engine.set_rescoring_context(context);
        if matches!(self.composed, Some(Composed::Candidates { .. })) {
            // 查一次只为按新前文重新记下要打分的文本，候选顺序此刻不变
            let _ = self.engine.query();
            self.schedule_rescoring();
        }
    }

    /// 缓冲变化之后：有整句路径等着打分就起防抖 / 停顿计时，否则停下。
    pub(super) fn schedule_rescoring(&mut self) {
        if self.rescore.is_hybrid() {
            self.rescore.schedule();
            if self.rescore.take_hybrid_needs_saver_reset() {
                self.engine.set_choice_tier(ChoiceTier::Saver);
                let _ = self.engine.query();
            }
            if !self.engine.rescoring_pending() {
                self.rescore.stop();
            }
            return;
        }
        if self.engine.rescoring_pending() {
            self.rescore.schedule();
        } else {
            self.rescore.stop();
        }
    }

    /// 工人循环下次该多久后来一次 [`Self::tick`]：在等重排、键位提示在等停顿就按它们的节拍，否则按配置热加载的一秒。
    pub fn next_tick(&self) -> Duration {
        [
            self.rescore.next_deadline(),
            self.key_hint.next_deadline(),
            self.word_notice
                .as_ref()
                .map(|(_, at)| at.saturating_duration_since(Instant::now())),
            self.pending_learning_flush
                .filter(|_| self.engine.composition().is_empty())
                .map(|at| at.saturating_duration_since(Instant::now())),
        ]
        .into_iter()
        .flatten()
        .fold(super::reload::CONFIG_POLL_INTERVAL, Duration::min)
    }

    /// 到点了：接上加载好的模型、推进重排、键位提示停顿到点就弹出、看一眼配置文件。工人循环超时与 DLL 的 `Poll` 都会调。
    pub fn tick(&mut self) {
        self.attach_loaded_model();
        self.advance_rescoring();
        self.advance_key_hint();
        self.poll_config_reload();
        if self.engine.composition().is_empty()
            && (self
                .pending_learning_flush
                .is_some_and(|at| at <= Instant::now())
                || self.last_flush.elapsed() >= super::LEARNING_FLUSH_INTERVAL)
        {
            self.flush_learning();
        }
        if self
            .word_notice
            .as_ref()
            .is_some_and(|(_, at)| *at <= Instant::now())
        {
            self.word_notice = None;
            let frame = self.self_drawn_frame();
            self.reconcile_candidates(&frame);
        }
        if self.engine.composition().is_empty()
            && !self.idle_trimmed
            && self.last_activity.elapsed() >= Duration::from_secs(120)
        {
            self.idle_trimmed = true;
            self.candidates.trim_idle();
            self.trim_process_working_set();
        }
    }

    #[cfg(windows)]
    fn trim_process_working_set(&self) {
        use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
        use windows::Win32::System::Threading::GetCurrentProcess;
        let _ = unsafe { EmptyWorkingSet(GetCurrentProcess()) };
    }

    #[cfg(not(windows))]
    fn trim_process_working_set(&self) {}

    /// 防抖 / 停顿到点就发请求；在等结果就收一次，收到了重查并重画当前页。
    fn advance_rescoring(&mut self) {
        if self.engine.composition().is_empty()
            || self.translation.is_some()
            || self.engine.is_private()
            || self.engine.uses_shape_only()
            || self.navigated
            || self.highlight >= self.config.page_size
        {
            self.rescore.stop();
            self.engine.cancel_rescoring();
            self.apply_choice_tier();
            return;
        }
        if self.rescore.debounce_elapsed() {
            let upgrade_due = self.rescore.is_hybrid_pause_upgrade_due();
            if upgrade_due {
                if self.navigated
                    || self.highlight >= self.config.page_size
                    || !self.engine.has_choice_model()
                {
                    self.rescore.stop();
                    self.apply_choice_tier();
                    return;
                }
                self.engine.set_choice_tier(ChoiceTier::Accurate);
                let _ = self.engine.query();
            } else if self.rescore.is_hybrid()
                && self.rescore.hybrid_target_tier() == ChoiceTier::Accurate
                && self.engine.has_choice_model()
            {
                self.engine.set_choice_tier(ChoiceTier::Accurate);
                let _ = self.engine.query();
            }
            if self.engine.request_rescoring() {
                self.rescore.start_polling();
            } else {
                self.rescore.stop();
                self.apply_choice_tier();
            }
        }
        if !self.rescore.polling() {
            return;
        }
        if !self.engine.poll_rescoring() {
            // 等太久多半是前文变了（上屏后接着打下一段）、结果作废；真卡住也只是这轮不重排
            if self.rescore.expired() {
                tracing::debug!("等本地整句模型超时，本轮不重排");
                self.rescore.stop();
                self.apply_choice_tier();
            }
            return;
        }
        if self.highlight >= self.config.page_size || self.navigated {
            self.rescore.stop();
            self.apply_choice_tier();
            return;
        }
        self.requery_rescored();
    }

    /// 分回来了：按重排后的顺序重建候选布局，云端词与整句补全留着，重画当前页。
    fn requery_rescored(&mut self) {
        let Ok(mut query) = self.engine.query() else {
            self.rescore.stop();
            self.apply_choice_tier();
            return;
        };
        let Some(Composed::Candidates {
            preedit,
            cursor,
            typed_keys,
            layout,
            spelling,
            ..
        }) = self.composed.as_mut()
        else {
            self.rescore.stop();
            self.apply_choice_tier();
            return;
        };
        let cloud = layout.cloud().to_vec();
        let mut rebuilt = CandidateLayout::new(
            std::mem::take(&mut query.candidates.items),
            self.config.page_size,
            self.config.cloud_slots,
        );
        if !cloud.is_empty() {
            if layout.cloud_first() {
                rebuilt.set_cloud_first(cloud);
            } else {
                rebuilt.set_cloud(cloud);
            }
        }
        *layout = rebuilt;
        (*preedit, *cursor, *typed_keys) = marked_parts(&query);
        **spelling = query;
        let frame = self.self_drawn_frame();
        self.reconcile_candidates(&frame);
        // 这次查询又记下了一批要算的（字分布回来后整句变了，新的一页还要选词打分；或者前文在结果回来之前换过）：
        // 用户还停着，不再等防抖，直接再来一轮
        if self.engine.rescoring_pending() && self.engine.request_rescoring() {
            self.rescore.start_polling();
        } else {
            let can_upgrade = self.engine.has_choice_model()
                && !self.navigated
                && self.highlight < self.config.page_size;
            if !self.rescore.complete_polling(can_upgrade) {
                self.apply_choice_tier();
            }
        }
    }
}

fn take_last_chars(text: &str, limit: usize) -> String {
    if limit == 0 {
        return String::new();
    }
    let count = text.chars().count();
    if count <= limit {
        return text.to_owned();
    }
    text.chars().skip(count - limit).collect()
}

/// 查询 Windows 当前供电状态：`(是否使用电池, 是否开启省电模式)`，供 `ZhiyiTier::Auto` 自适应降档。
fn windows_power_state() -> (bool, bool) {
    #[cfg(windows)]
    {
        use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        let mut status = SYSTEM_POWER_STATUS::default();
        if unsafe { GetSystemPowerStatus(&mut status) }.is_ok() {
            let on_battery = status.ACLineStatus == 0;
            let low_power = status.SystemStatusFlag != 0;
            return (on_battery, low_power);
        }
    }
    (false, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_learning_flush_does_not_busy_spin_while_composing() {
        let dict = yima_dictionary::Dictionary::parse("你\tni\t10\n").unwrap();
        let mut router = Router::new(yima_core::Engine::new(dict), crate::dispatch::RouterConfig::default());
        router.engine.push('n');
        assert!(!router.engine.composition().is_empty());
        router.pending_learning_flush = Some(Instant::now() - Duration::from_secs(1));

        assert!(router.next_tick() >= Duration::from_millis(100));
        router.tick();
        assert!(router.pending_learning_flush.is_some());

        router.engine.clear();
        assert_eq!(router.next_tick(), Duration::ZERO);
        router.tick();
        assert!(router.pending_learning_flush.is_none());
    }
}
