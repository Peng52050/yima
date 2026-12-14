use std::path::Path;

use serde::Deserialize;

use crate::NeuralError;

/// 维度上限。真模型离得远：通变 4~8 层、`n_embd` 256~512、上下文 128~512。
/// 超过上限的 `config.json` 只可能来自坏文件或被改过的包，按损坏处理。
const MAX_VOCAB: usize = 1 << 21;
const MAX_LAYER: usize = 128;
const MAX_EMBD: usize = 8192;
const MAX_CONTEXT: usize = 8192;

/// 神经网络骨架类型：保留旧版 GPT-2 兼容，新增 `MicroQwen`（RoPE + GQA + SwiGLU + RMSNorm）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelArch {
    #[default]
    Gpt2,
    MicroQwen,
}

const fn default_rope_theta() -> f32 {
    10_000.0
}

const fn default_rms_norm_eps() -> f32 {
    1e-6
}

/// 模型结构，来自导出目录的 `config.json`（训练脚本 `common.py::ModelConfig` 原样写出）。
#[derive(Debug, Clone, Deserialize)]
pub struct ModelConfig {
    /// 字表大小。
    pub vocab_size: usize,

    /// 层数。
    pub n_layer: usize,

    /// 隐层宽度。
    pub n_embd: usize,

    /// 注意力头数。
    pub n_head: usize,

    /// 最长上下文（token 数），位置嵌入的行数。
    pub context: usize,

    /// 模型架构类型（默认 `gpt2`，`yima-micro-24m-q8.ymm` 使用 `micro_qwen`）。
    #[serde(default)]
    pub arch: ModelArch,

    /// GQA 的 KV 头数；缺省等于 `n_head`（退化为标准 MHA）。
    #[serde(default)]
    pub n_kv_head: Option<usize>,

    /// RoPE 旋转基频（默认 `10000.0`）。
    #[serde(default = "default_rope_theta")]
    pub rope_theta: f32,

    /// SwiGLU FFN 中间层维度（默认 `4 * n_embd`）。
    #[serde(default)]
    pub intermediate_size: Option<usize>,

    /// RMSNorm 数值稳定项（默认 `1e-6`）。
    #[serde(default = "default_rms_norm_eps")]
    pub rms_norm_eps: f32,

    /// 缺省为旧版通变的按键序列。
    #[serde(default)]
    pub(super) input_spec: InputSpec,
}

impl ModelConfig {
    /// 解析 `config.json` 的正文；`path` 只用来报错。
    pub(crate) fn from_json(text: &str, path: &Path) -> Result<Self, NeuralError> {
        let config: Self = serde_json::from_str(text).map_err(|source| NeuralError::Json {
            path: path.to_owned(),
            source,
        })?;
        config.validate()?;
        Ok(config)
    }

    /// 维度得自洽、得有上限。
    ///
    /// `n_head` 是 0 会在注意力里除零 panic；`n_layer` 给个十亿，`Vec::with_capacity` 直接分配失败 abort
    /// —— 这两种都不是「加载失败」，而是把整个进程带走。所以先在这里挡掉。
    /// 有效 KV 头数（未显式配置时等于 `n_head`）。
    pub fn effective_kv_heads(&self) -> usize {
        self.n_kv_head.unwrap_or(self.n_head)
    }

    fn validate(&self) -> Result<(), NeuralError> {
        if self.n_head == 0 {
            return Err(NeuralError::Corrupt("config n_head is zero"));
        }
        let kv_heads = self.effective_kv_heads();
        if kv_heads == 0 || !self.n_head.is_multiple_of(kv_heads) {
            return Err(NeuralError::Corrupt(
                "config n_head is not a multiple of n_kv_head",
            ));
        }
        if self.n_embd == 0 || self.n_embd > MAX_EMBD {
            return Err(NeuralError::Corrupt("config n_embd out of range"));
        }
        if !self.n_embd.is_multiple_of(self.n_head) {
            return Err(NeuralError::Corrupt(
                "config n_embd is not a multiple of n_head",
            ));
        }
        if self.arch == ModelArch::MicroQwen && !(self.n_embd / self.n_head).is_multiple_of(2) {
            return Err(NeuralError::Corrupt(
                "micro_qwen head_dim must be even for RoPE",
            ));
        }
        if self.n_layer == 0 || self.n_layer > MAX_LAYER {
            return Err(NeuralError::Corrupt("config n_layer out of range"));
        }
        if self.context == 0 || self.context > MAX_CONTEXT {
            return Err(NeuralError::Corrupt("config context out of range"));
        }
        if self.vocab_size == 0 || self.vocab_size > MAX_VOCAB {
            return Err(NeuralError::Corrupt("config vocab_size out of range"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(json: &str) -> Result<ModelConfig, NeuralError> {
        ModelConfig::from_json(json, Path::new("config.json"))
    }

    #[test]
    fn accepts_a_normal_model() {
        let parsed = config(
            r#"{"vocab_size": 12000, "n_layer": 6, "n_embd": 384, "n_head": 6, "context": 256}"#,
        )
        .unwrap();
        assert_eq!(parsed.n_layer, 6);
        assert_eq!(parsed.arch, ModelArch::Gpt2);
        assert_eq!(parsed.effective_kv_heads(), 6);
    }

    #[test]
    fn accepts_micro_qwen_rope_gqa_config() {
        let parsed = config(
            r#"{"vocab_size": 16000, "n_layer": 8, "n_embd": 384, "n_head": 6, "n_kv_head": 2, "context": 256, "arch": "micro_qwen", "rope_theta": 10000.0, "intermediate_size": 1024}"#,
        )
        .unwrap();
        assert_eq!(parsed.arch, ModelArch::MicroQwen);
        assert_eq!(parsed.effective_kv_heads(), 2);
    }

    #[test]
    fn rejects_dimensions_that_would_kill_the_process() {
        // 除零
        assert!(
            config(
                r#"{"vocab_size": 12000, "n_layer": 6, "n_embd": 384, "n_head": 0, "context": 256}"#
            )
            .is_err()
        );
        // 分配失败（Vec::with_capacity(n_layer)）
        assert!(config(r#"{"vocab_size": 12000, "n_layer": 1000000000, "n_embd": 384, "n_head": 6, "context": 256}"#).is_err());
        // 头数除不尽隐层宽度
        assert!(
            config(
                r#"{"vocab_size": 12000, "n_layer": 6, "n_embd": 384, "n_head": 5, "context": 256}"#
            )
            .is_err()
        );
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(super) struct InputSpec {
    #[serde(default)]
    pub input_format: String,

    #[serde(default)]
    pub context_chars: usize,

    #[serde(default)]
    pub input_modes: bool,
}

impl InputSpec {
    pub fn uses_context(&self) -> bool {
        self.input_format == "p2c-context-v1"
    }
}
