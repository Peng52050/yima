use yima_core::PredictionPolicy;
use serde::{Deserialize, Serialize};

/// 网络预测与整句候选翻译共用的服务配置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PredictConfig {
    /// 是否启用。
    pub enabled: bool,

    /// 停顿后自动联想；关闭时仅显式触发。
    pub automatic: bool,

    /// OpenAI 兼容接口地址（不含 `/chat/completions`）。
    pub base_url: String,

    /// 模型名。
    pub model: String,

    /// 密钥。留空则读 `api_key_env` 指定的环境变量。
    pub api_key: Option<String>,

    /// 存放密钥的环境变量名。
    pub api_key_env: String,

    /// 单次请求超时（毫秒），超时即丢。
    pub timeout_ms: u64,

    /// 防抖：停止敲键多久之后才真正发请求（毫秒）。
    pub debounce_ms: u64,

    /// 两次网络请求起始之间的最短间隔（毫秒），缓存命中不等待。
    pub min_interval_ms: u64,

    /// 光标前最多发多少个字符。
    pub lookback: usize,

    /// 光标后最多发多少个字符。
    pub lookahead: usize,

    /// 云端词最多补进候选窗口第一页末尾几格；0 表示不要云端词，只要整句补全。
    pub slots: usize,

    /// 组句中要不要整句补全。
    pub sentence: bool,

    /// 上屏的整句翻成学习语言，记进生词本的时间线（只发那一句）。
    pub vocabulary_translation: bool,

    /// 推理强度，随请求发 `reasoning_effort`：`none` 关掉模型的思考（联想要的是快，不是想），
    /// 其余 minimal / low / medium / high / xhigh 照传；留空则不发（给不认这个参数的接口）。
    /// DeepSeek V4 这类默认带思考的模型不关会把 token 预算全花在思考上，正文为空。
    pub reasoning_effort: String,
}

impl Default for PredictConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            automatic: true,
            base_url: "https://api.deepseek.com".to_owned(),
            model: "deepseek-flash".to_owned(),
            api_key: None,
            api_key_env: "YIMA_API_KEY".to_owned(),
            timeout_ms: 5000,
            debounce_ms: 300,
            min_interval_ms: 3000,
            lookback: 64,
            lookahead: 32,
            slots: 2,
            sentence: true,
            vocabulary_translation: true,
            reasoning_effort: "none".to_owned(),
        }
    }
}

/// 本地离线 OpenAI 兼容服务（Ollama / llama-server）一键预设。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalLlmPreset {
    pub label: &'static str,
    pub base_url: &'static str,
    pub model: &'static str,
}

/// 推荐的本地离线大模型预设（0 MB 安装包增量，100% 本地隐私）。
pub const LOCAL_LLM_PRESETS: &[LocalLlmPreset] = &[
    LocalLlmPreset {
        label: "Ollama (Qwen3-0.6B)",
        base_url: "http://127.0.0.1:11434/v1",
        model: "qwen3:0.6b",
    },
    LocalLlmPreset {
        label: "Ollama (Qwen2.5-1.5B)",
        base_url: "http://127.0.0.1:11434/v1",
        model: "qwen2.5:1.5b",
    },
    LocalLlmPreset {
        label: "llama.cpp (llama-server)",
        base_url: "http://127.0.0.1:8080/v1",
        model: "local-model",
    },
];

impl PredictConfig {
    /// 是否指向本机环回地址（`127.0.0.1` / `localhost` / `[::1]`），本地 Ollama / llama-server 可免 API Key。
    pub fn is_local_endpoint(&self) -> bool {
        let trimmed = self.base_url.trim();
        let after_scheme = trimmed
            .strip_prefix("http://")
            .or_else(|| trimmed.strip_prefix("https://"))
            .unwrap_or(trimmed);
        let authority = after_scheme.split('/').next().unwrap_or("");
        let host = if authority.starts_with('[') {
            authority
                .split(']')
                .next()
                .map(|s| &s[1..])
                .unwrap_or("")
        } else {
            authority.split(':').next().unwrap_or("")
        };
        host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
    }

    /// 配置里的密钥优先，其次环境变量；本机环回地址未配密钥时返回 `"local"` 占位以允许免 Key 直连。
    pub fn resolve_api_key(&self) -> Option<String> {
        self.api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .map(str::to_owned)
            .or_else(|| std::env::var(&self.api_key_env).ok())
            .filter(|k| !k.trim().is_empty())
            .or_else(|| self.is_local_endpoint().then(|| "local".to_owned()))
    }

    pub fn policy(&self) -> PredictionPolicy {
        PredictionPolicy {
            automatic: self.automatic,
            before: self.lookback,
            after: self.lookahead,
            slots: self.slots,
            // 比槽位多要两条，与本地候选重复的去掉后还能填满；问字模式的答案也按这个数要
            max_items: self.slots.max(1) + 2,
            sentence: self.sentence,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_endpoints_allow_empty_api_key_while_remote_requires_key() {
        for url in [
            "http://127.0.0.1:11434/v1",
            "http://localhost:8080/v1",
            "http://[::1]:11434/v1",
        ] {
            let cfg = PredictConfig {
                base_url: url.to_owned(),
                api_key: None,
                api_key_env: "YIMA_TEST_UNSET_API_KEY_ENV".to_owned(),
                ..PredictConfig::default()
            };
            assert!(cfg.is_local_endpoint(), "expected local: {url}");
            assert_eq!(cfg.resolve_api_key().as_deref(), Some("local"));
        }

        let remote = PredictConfig {
            base_url: "https://api.deepseek.com".to_owned(),
            api_key: None,
            api_key_env: "YIMA_TEST_UNSET_API_KEY_ENV".to_owned(),
            ..PredictConfig::default()
        };
        assert!(!remote.is_local_endpoint());
        assert_eq!(remote.resolve_api_key(), None);
    }
}
