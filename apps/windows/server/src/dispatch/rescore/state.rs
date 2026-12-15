//! 本地整句模型的节拍状态机：支持 `keystroke`（按键后短防抖）、`pause`（停键后延迟触发）
//! 与 `hybrid`（先用 Saver 快速重排，停顿满 `pause_delay_ms` 后再升档 Accurate）。
//! Server 没有定时器，工人循环按 [`RescoreState::next_deadline`] 给的时长等消息，超时就来一次 `tick`。

use std::time::{Duration, Instant};

use yima_core::ChoiceTier;

/// `keystroke` 模式与 `hybrid` 快速首轮的防抖时长：短到停键后很快换好首选，又避免连击时排队。
pub(super) const KEYSTROKE_DEBOUNCE: Duration = Duration::from_millis(30);

/// 轮询间隔：模型一次几十毫秒。
pub(super) const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// 默认停顿触发延迟（毫秒）。
const DEFAULT_PAUSE_DELAY: Duration = Duration::from_millis(180);

/// 默认最长等结果超时（毫秒）。
const DEFAULT_TIMEOUT: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum TriggerMode {
    #[default]
    Keystroke,
    Pause,
    Hybrid,
}

impl TriggerMode {
    fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pause" => Self::Pause,
            "hybrid" => Self::Hybrid,
            _ => Self::Keystroke,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum HybridStage {
    #[default]
    QuickSaver,
    WaitPauseUpgrade,
    AccurateDone,
}

/// 重排的进行态。
#[derive(Debug)]
pub(crate) struct RescoreState {
    trigger_mode: TriggerMode,
    pause_delay: Duration,
    timeout: Duration,

    /// 最近一次输入或上下文变化时间，用于 `pause` / `hybrid` 计算停顿时长。
    last_input_at: Option<Instant>,

    /// 当前等待触发的计时起点；有它表示在等防抖或停顿阈值到点。
    wanted_since: Option<Instant>,

    /// 本轮请求发出的时间；有它表示在等后台结果。
    polling_since: Option<Instant>,

    /// `hybrid` 模式所处阶段。
    hybrid_stage: HybridStage,

    /// `hybrid` 在非 `QuickSaver` 阶段被打断重排时，需要把 Engine 切回 Saver 再重查。
    hybrid_needs_saver_reset: bool,
}

impl Default for RescoreState {
    fn default() -> Self {
        Self {
            trigger_mode: TriggerMode::Keystroke,
            pause_delay: DEFAULT_PAUSE_DELAY,
            timeout: DEFAULT_TIMEOUT,
            last_input_at: None,
            wanted_since: None,
            polling_since: None,
            hybrid_stage: HybridStage::QuickSaver,
            hybrid_needs_saver_reset: false,
        }
    }
}

impl RescoreState {
    /// 同步配置里的触发模式、停顿延迟与超时时长。
    pub(super) fn configure(&mut self, trigger_mode: &str, pause_delay_ms: u64, timeout_ms: u64) {
        let next_mode = TriggerMode::parse(trigger_mode);
        if next_mode != self.trigger_mode {
            self.hybrid_stage = HybridStage::QuickSaver;
            self.hybrid_needs_saver_reset = false;
        }
        self.trigger_mode = next_mode;
        self.pause_delay = Duration::from_millis(pause_delay_ms);
        self.timeout = Duration::from_millis(timeout_ms);
    }

    pub(super) fn is_hybrid(&self) -> bool {
        self.trigger_mode == TriggerMode::Hybrid
    }

    pub(super) fn is_hybrid_pause_upgrade_due(&self) -> bool {
        self.trigger_mode == TriggerMode::Hybrid
            && self.hybrid_stage == HybridStage::WaitPauseUpgrade
    }

    pub(super) fn take_hybrid_needs_saver_reset(&mut self) -> bool {
        std::mem::take(&mut self.hybrid_needs_saver_reset)
    }

    /// 又敲了一键（或前文刚更新）：重新计时。
    pub(super) fn schedule(&mut self) {
        self.schedule_at(Instant::now());
    }

    pub(super) fn schedule_at(&mut self, now: Instant) {
        self.last_input_at = Some(now);
        self.wanted_since = Some(now);
        if self.trigger_mode == TriggerMode::Hybrid && self.hybrid_stage != HybridStage::QuickSaver
        {
            self.hybrid_needs_saver_reset = true;
        }
        self.hybrid_stage = HybridStage::QuickSaver;
    }

    fn active_delay(&self) -> Duration {
        match self.trigger_mode {
            TriggerMode::Keystroke => KEYSTROKE_DEBOUNCE,
            TriggerMode::Pause => self.pause_delay,
            TriggerMode::Hybrid => match self.hybrid_stage {
                HybridStage::QuickSaver => KEYSTROKE_DEBOUNCE.min(self.pause_delay),
                HybridStage::WaitPauseUpgrade => self.pause_delay,
                HybridStage::AccurateDone => KEYSTROKE_DEBOUNCE,
            },
        }
    }

    /// 当前阶段要触发重排时应使用的知意档位（仅 `hybrid` 模式覆写）。
    pub(super) fn hybrid_target_tier_at(&self, now: Instant) -> ChoiceTier {
        match self.hybrid_stage {
            HybridStage::QuickSaver => {
                if self
                    .last_input_at
                    .is_some_and(|t| now.saturating_duration_since(t) >= self.pause_delay)
                {
                    ChoiceTier::Accurate
                } else {
                    ChoiceTier::Saver
                }
            }
            HybridStage::WaitPauseUpgrade | HybridStage::AccurateDone => ChoiceTier::Accurate,
        }
    }

    pub(super) fn hybrid_target_tier(&self) -> ChoiceTier {
        self.hybrid_target_tier_at(Instant::now())
    }

    /// 防抖或停顿延迟到点了没。
    pub(super) fn debounce_elapsed(&self) -> bool {
        self.debounce_elapsed_at(Instant::now())
    }

    pub(super) fn debounce_elapsed_at(&self, now: Instant) -> bool {
        if self.wanted_since.is_none() {
            return false;
        }
        if self.trigger_mode == TriggerMode::Hybrid
            && self.hybrid_stage == HybridStage::WaitPauseUpgrade
        {
            return self
                .last_input_at
                .is_some_and(|since| now.saturating_duration_since(since) >= self.pause_delay);
        }
        let delay = self.active_delay();
        self.wanted_since
            .is_some_and(|since| now.saturating_duration_since(since) >= delay)
    }

    /// 请求已发出：开始等结果。
    pub(super) fn start_polling(&mut self) {
        self.start_polling_at(Instant::now());
    }

    pub(super) fn start_polling_at(&mut self, now: Instant) {
        self.wanted_since = None;
        self.polling_since = Some(now);
        if self.trigger_mode == TriggerMode::Hybrid {
            match self.hybrid_stage {
                HybridStage::QuickSaver => {
                    if self
                        .last_input_at
                        .is_some_and(|t| now.saturating_duration_since(t) >= self.pause_delay)
                    {
                        self.hybrid_stage = HybridStage::AccurateDone;
                    }
                }
                HybridStage::WaitPauseUpgrade => {
                    self.hybrid_stage = HybridStage::AccurateDone;
                }
                HybridStage::AccurateDone => {}
            }
        }
    }

    pub(super) fn polling(&self) -> bool {
        self.polling_since.is_some()
    }

    /// 一轮请求完成且没有紧接着的同阶段重查：若为 `hybrid` 首轮且适用，转入等待停顿升级 Accurate；返回是否仍在等待升级。
    pub(super) fn complete_polling(&mut self, can_upgrade: bool) -> bool {
        self.complete_polling_at(can_upgrade, Instant::now())
    }

    pub(super) fn complete_polling_at(&mut self, can_upgrade: bool, now: Instant) -> bool {
        self.polling_since = None;
        if can_upgrade
            && self.trigger_mode == TriggerMode::Hybrid
            && self.hybrid_stage == HybridStage::QuickSaver
        {
            self.hybrid_stage = HybridStage::WaitPauseUpgrade;
            self.wanted_since = Some(now);
            return true;
        }
        self.wanted_since = None;
        self.last_input_at = None;
        self.hybrid_stage = HybridStage::QuickSaver;
        false
    }

    /// 等结果等太久了。
    pub(super) fn expired(&self) -> bool {
        self.expired_at(Instant::now())
    }

    pub(super) fn expired_at(&self, now: Instant) -> bool {
        self.polling_since
            .is_some_and(|since| now.saturating_duration_since(since) > self.timeout)
    }

    /// 什么都不等。
    pub(super) fn stop(&mut self) {
        self.last_input_at = None;
        self.wanted_since = None;
        self.polling_since = None;
        self.hybrid_stage = HybridStage::QuickSaver;
        self.hybrid_needs_saver_reset = false;
    }

    /// 下一次该来 `tick` 的时长；什么都不等为 `None`。
    pub(super) fn next_deadline(&self) -> Option<Duration> {
        self.next_deadline_at(Instant::now())
    }

    pub(super) fn next_deadline_at(&self, now: Instant) -> Option<Duration> {
        if self.polling_since.is_some() {
            return Some(POLL_INTERVAL);
        }
        let wanted = self.wanted_since?;
        if self.trigger_mode == TriggerMode::Hybrid
            && self.hybrid_stage == HybridStage::WaitPauseUpgrade
        {
            return self.last_input_at.map(|since| {
                self.pause_delay
                    .saturating_sub(now.saturating_duration_since(since))
            });
        }
        let delay = self.active_delay();
        Some(delay.saturating_sub(now.saturating_duration_since(wanted)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_mode_waits_until_pause_delay_after_last_keystroke() {
        let mut state = RescoreState::default();
        state.configure("pause", 180, 1500);

        let t0 = Instant::now();
        state.schedule_at(t0);
        assert!(!state.debounce_elapsed_at(t0 + Duration::from_millis(100)));
        assert_eq!(
            state.next_deadline_at(t0 + Duration::from_millis(100)),
            Some(Duration::from_millis(80))
        );

        // 100ms 时再敲一键，停顿计时必须重置
        let t1 = t0 + Duration::from_millis(100);
        state.schedule_at(t1);
        assert!(!state.debounce_elapsed_at(t1 + Duration::from_millis(179)));
        assert!(state.debounce_elapsed_at(t1 + Duration::from_millis(180)));
    }

    #[test]
    fn configurable_timeout_triggers_expiration() {
        let mut state = RescoreState::default();
        state.configure("keystroke", 180, 450);

        let t0 = Instant::now();
        state.schedule_at(t0);
        let t_req = t0 + Duration::from_millis(30);
        assert!(state.debounce_elapsed_at(t_req));
        state.start_polling_at(t_req);
        assert!(state.polling());
        assert_eq!(state.next_deadline_at(t_req), Some(POLL_INTERVAL));

        assert!(!state.expired_at(t_req + Duration::from_millis(450)));
        assert!(state.expired_at(t_req + Duration::from_millis(451)));
    }

    #[test]
    fn hybrid_mode_runs_saver_quickly_then_upgrades_to_accurate_after_pause() {
        let mut state = RescoreState::default();
        state.configure("hybrid", 180, 1500);

        let t0 = Instant::now();
        state.schedule_at(t0);

        // 30ms 后触发快速 Saver
        let t_fast = t0 + Duration::from_millis(30);
        assert!(state.debounce_elapsed_at(t_fast));
        assert_eq!(state.hybrid_target_tier_at(t_fast), ChoiceTier::Saver);
        state.start_polling_at(t_fast);

        // 70ms 时 Saver 完成，转入等待停顿升级（还剩 110ms 到 180ms）
        let t_fast_done = t0 + Duration::from_millis(70);
        assert!(state.complete_polling_at(true, t_fast_done));
        assert!(state.is_hybrid_pause_upgrade_due());
        assert!(!state.debounce_elapsed_at(t0 + Duration::from_millis(179)));
        assert_eq!(
            state.next_deadline_at(t0 + Duration::from_millis(100)),
            Some(Duration::from_millis(80))
        );

        // 180ms 停顿阈值到达，升档 Accurate
        let t_pause = t0 + Duration::from_millis(180);
        assert!(state.debounce_elapsed_at(t_pause));
        assert_eq!(state.hybrid_target_tier_at(t_pause), ChoiceTier::Accurate);
        state.start_polling_at(t_pause);

        let t_acc_done = t0 + Duration::from_millis(220);
        assert!(!state.complete_polling_at(true, t_acc_done));
        assert_eq!(state.next_deadline_at(t_acc_done), None);
    }

    #[test]
    fn hybrid_new_keystroke_during_upgrade_wait_resets_to_saver() {
        let mut state = RescoreState::default();
        state.configure("hybrid", 180, 1500);

        let t0 = Instant::now();
        state.schedule_at(t0);
        state.start_polling_at(t0 + Duration::from_millis(30));
        assert!(state.complete_polling_at(true, t0 + Duration::from_millis(60)));

        // 等待升档期间用户继续按键：应回到 QuickSaver 且请求重置 Engine 档位
        state.schedule_at(t0 + Duration::from_millis(90));
        assert!(!state.is_hybrid_pause_upgrade_due());
        assert!(state.take_hybrid_needs_saver_reset());
        assert_eq!(
            state.hybrid_target_tier_at(t0 + Duration::from_millis(120)),
            ChoiceTier::Saver
        );
    }
}
