//! 模型的后台加载：加载并预热要几百毫秒到几秒，不能挡住按键；加载完由 Router 在下一次消息时接上。
//! 支持通过 `Arc<AtomicBool>` 取消标记在卸载或切换模型时立即中止在途加载与预热，并尽快释放句柄。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use yima_core::ChoiceModel;
use yima_core::sentence::SentenceScorer;
use yima_neural::zhiyi::ChoiceScorer;
use yima_neural::{CharScorer, NeuralError, P2cScorer};
use yima_platform::LocalModelConfig;

use super::models::ModelFiles;

/// `threads = 0`（自动）时知意 ONNX 默认使用的推理线程数。
const DEFAULT_AUTO_ZHIYI_THREADS: usize = 2;

/// 加载线程送回来的模型。
pub(super) enum LoadedModel {
    /// 含章：整句重打分。
    Sentence(Box<dyn SentenceScorer>),

    /// 知意：选词重排。
    Choice(Arc<dyn ChoiceModel>),
}

/// 一次进行中的加载。
pub(crate) struct ModelLoader {
    result: Receiver<Result<LoadedModel, NeuralError>>,
    cancelled: Arc<AtomicBool>,
}

/// 一次加载的结局。
pub(super) enum Loaded {
    /// 还在加载。
    Pending,

    /// 加载好了（或失败了）。
    Done(Result<LoadedModel, NeuralError>),

    /// 加载线程没了（起不来 / panic / 已取消）。
    Gone,
}

impl ModelLoader {
    /// 起线程加载并预热一次；线程起不来返回 `None`。
    pub(super) fn spawn(files: ModelFiles, config: &LocalModelConfig) -> Option<Self> {
        let cancelled = Arc::new(AtomicBool::new(false));
        yima_neural::set_inference_threads(config.effective_threads());
        let threads = config
            .effective_threads()
            .unwrap_or(DEFAULT_AUTO_ZHIYI_THREADS);
        let device = config.normalized_device();
        Self::spawn_with_token(files, threads, device, cancelled)
    }

    /// 带取消令牌起线程加载并预热，供运行时与单元测试共用。
    pub(super) fn spawn_with_token(
        files: ModelFiles,
        threads: usize,
        device: &str,
        cancelled: Arc<AtomicBool>,
    ) -> Option<Self> {
        let (tx, result) = channel();
        let cancel_flag = Arc::clone(&cancelled);
        let threads = threads.clamp(1, 8);
        let device = device.to_owned();
        let spawned = std::thread::Builder::new()
            .name("yima-model-load".to_owned())
            .spawn(move || {
                let Some(outcome) = load_with_cancel(&files, threads, &device, &cancel_flag) else {
                    tracing::debug!("本地模型加载已取消，释放句柄");
                    return;
                };
                if is_cancelled(&cancel_flag) {
                    drop(outcome);
                    tracing::debug!("本地模型预热后被取消，放弃挂载并释放句柄");
                    return;
                }
                let _ = tx.send(outcome);
            });
        match spawned {
            Ok(_) => Some(Self { result, cancelled }),
            Err(error) => {
                tracing::warn!(%error, "起不了模型加载线程，本地模型不用");
                None
            }
        }
    }

    /// 立即标记取消；在途线程会在加载/预热检查点中止并释放文件句柄。
    pub(super) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    /// 看一眼有没有结果，不阻塞。已取消时直接返回 [`Loaded::Gone`]。
    pub(super) fn poll(&self) -> Loaded {
        if is_cancelled(&self.cancelled) {
            return Loaded::Gone;
        }
        match self.result.try_recv() {
            Ok(result) => Loaded::Done(result),
            Err(TryRecvError::Empty) => Loaded::Pending,
            Err(TryRecvError::Disconnected) => Loaded::Gone,
        }
    }
}

impl Drop for ModelLoader {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn is_cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Acquire)
}

fn load_with_cancel(
    files: &ModelFiles,
    threads: usize,
    device: &str,
    cancel: &AtomicBool,
) -> Option<Result<LoadedModel, NeuralError>> {
    if is_cancelled(cancel) {
        return None;
    }
    let started = std::time::Instant::now();
    let loaded = match files {
        ModelFiles::Sentence(path) => load_sentence(path, cancel),
        ModelFiles::Zhiyi { dir } => {
            if device == "directml" {
                tracing::info!("纯 Rust CPU SIMD 版知意不走 DirectML，按 CPU 设备加载");
            }
            load_zhiyi_safetensors(dir, cancel)
        }
        ModelFiles::ZhiyiOnnx { dir, runtime } => {
            if device == "directml" {
                tracing::info!(
                    "ONNX 知意当前版本已固定回退至 CPU 推理，DirectML 配置自动回退至 CPU"
                );
            }
            load_zhiyi_onnx(dir, runtime, threads, cancel)
        }
    }?;
    if let Ok((_, kind)) = &loaded {
        let path = match files {
            ModelFiles::Sentence(path) => path,
            ModelFiles::Zhiyi { dir } | ModelFiles::ZhiyiOnnx { dir, .. } => dir,
        };
        tracing::info!(
            path = %path.display(),
            kind,
            threads,
            device,
            total_ms = started.elapsed().as_millis(),
            "本地模型已加载并预热"
        );
    }
    Some(loaded.map(|(model, _)| model))
}

fn load_sentence(
    path: &std::path::Path,
    cancel: &AtomicBool,
) -> Option<Result<(LoadedModel, &'static str), NeuralError>> {
    let scorer = match CharScorer::load(path) {
        Ok(scorer) => scorer,
        Err(error) => return Some(Err(error)),
    };
    if is_cancelled(cancel) {
        drop(scorer);
        return None;
    }
    if scorer.vocab().sep().is_some() {
        let p2c = P2cScorer::new(scorer).expect("P2C vocab checked above");
        if let Err(error) = p2c.0.score_p2c("ni", &["你"]) {
            return Some(Err(error));
        }
        if is_cancelled(cancel) {
            drop(p2c);
            return None;
        }
        Some(Ok((LoadedModel::Sentence(Box::new(p2c)), "含章·通变")))
    } else {
        if let Err(error) = scorer.score("", &["的"]) {
            return Some(Err(error));
        }
        if is_cancelled(cancel) {
            drop(scorer);
            return None;
        }
        Some(Ok((LoadedModel::Sentence(Box::new(scorer)), "含章·知微")))
    }
}

/// 纯 Rust SIMD safetensors 版知意：加载并预热一次。
fn load_zhiyi_safetensors(
    dir: &std::path::Path,
    cancel: &AtomicBool,
) -> Option<Result<(LoadedModel, &'static str), NeuralError>> {
    let scorer = match ChoiceScorer::load(dir) {
        Ok(scorer) => scorer,
        Err(error) => return Some(Err(error)),
    };
    if is_cancelled(cancel) {
        drop(scorer);
        return None;
    }
    let typed = scorer.letter_units("ni");
    if let Err(error) = scorer.score("", &typed, &["ni", "nin"]) {
        return Some(Err(error));
    }
    if is_cancelled(cancel) {
        drop(scorer);
        return None;
    }
    Some(Ok((LoadedModel::Choice(Arc::new(scorer)), "知意")))
}

/// 旧版 ONNX 知意：加载并预热一次（第一次前向要做图优化）。
fn load_zhiyi_onnx(
    dir: &std::path::Path,
    runtime: &std::path::Path,
    threads: usize,
    cancel: &AtomicBool,
) -> Option<Result<(LoadedModel, &'static str), NeuralError>> {
    let scorer = match ChoiceScorer::load_onnx(dir, runtime, threads) {
        Ok(scorer) => scorer,
        Err(error) => return Some(Err(error)),
    };
    if is_cancelled(cancel) {
        drop(scorer);
        return None;
    }
    let typed = scorer.letter_units("ni");
    if let Err(error) = scorer.score("", &typed, &["ni", "nin"]) {
        return Some(Err(error));
    }
    if is_cancelled(cancel) {
        drop(scorer);
        return None;
    }
    Some(Ok((LoadedModel::Choice(Arc::new(scorer)), "知意 (ONNX)")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_token_cancels_in_flight_loader_immediately() {
        let missing = ModelFiles::Zhiyi {
            dir: std::env::temp_dir().join("yima-loader-cancel-nonexistent"),
        };
        let cancel = Arc::new(AtomicBool::new(true));
        let loader = ModelLoader::spawn_with_token(missing, 4, "cpu", Arc::clone(&cancel))
            .expect("spawn loader");
        // 已置位取消标记时，poll 立即返回 Gone 且后台线程不会投递任何结果
        assert!(matches!(loader.poll(), Loaded::Gone));
        assert!(cancel.load(Ordering::Acquire));

        let fresh_cancel = Arc::new(AtomicBool::new(false));
        let loader2 = ModelLoader::spawn_with_token(
            ModelFiles::Zhiyi {
                dir: std::env::temp_dir().join("yima-loader-cancel-drop-test"),
            },
            2,
            "cpu",
            Arc::clone(&fresh_cancel),
        )
        .expect("spawn loader2");
        loader2.cancel();
        assert!(fresh_cancel.load(Ordering::Acquire));
        assert!(matches!(loader2.poll(), Loaded::Gone));

        // Drop 也会自动置位取消标记
        let drop_cancel = Arc::new(AtomicBool::new(false));
        let loader3 = ModelLoader::spawn_with_token(
            ModelFiles::Zhiyi {
                dir: std::env::temp_dir().join("yima-loader-drop-flag-test"),
            },
            2,
            "cpu",
            Arc::clone(&drop_cancel),
        )
        .expect("spawn loader3");
        drop(loader3);
        assert!(drop_cancel.load(Ordering::Acquire));
    }
}
