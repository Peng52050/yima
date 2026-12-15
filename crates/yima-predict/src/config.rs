use serde::{Deserialize, Serialize};
use yima_core::PredictionPolicy;

/// 网络预测与整句候选翻译共用的服务配置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PredictConfig {
    /// 是否授权联想（不包含翻译）。
    pub enabled: bool,

    /// 是否授权向所选服务发送翻译文本。
    pub translation_enabled: bool,

    /// 是否允许上述功能连接本机环回服务；独立于功能开关和 Ollama 管理权限。
    pub local_service_enabled: bool,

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
            translation_enabled: false,
            local_service_enabled: false,
            automatic: false,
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
            vocabulary_translation: false,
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
    /// 只认可不含用户凭据、查询参数或片段的 HTTP(S) 服务地址。
    pub(crate) fn endpoint(base_url: &str) -> Option<reqwest::Url> {
        let endpoint = reqwest::Url::parse(base_url.trim()).ok()?;
        (matches!(endpoint.scheme(), "http" | "https")
            && endpoint.has_host()
            && endpoint.username().is_empty()
            && endpoint.password().is_none()
            && endpoint.query().is_none()
            && endpoint.fragment().is_none())
        .then_some(endpoint)
    }

    /// 结构化识别环回；不会把 `localhost:password@example.com` 当成本地服务。
    pub fn is_local_endpoint(&self) -> bool {
        Self::endpoint(&self.base_url).is_some_and(|url| Self::is_loopback(&url))
    }

    pub(crate) fn is_loopback(url: &reqwest::Url) -> bool {
        match url.host_str() {
            Some("localhost" | "localhost.") => true,
            Some(host) => host
                .trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.to_canonical().is_loopback()),
            None => false,
        }
    }

    fn endpoint_allowed(&self) -> bool {
        Self::endpoint(&self.base_url)
            .is_some_and(|url| !Self::is_loopback(&url) || self.local_service_enabled)
    }

    pub fn prediction_allowed(&self) -> bool {
        self.enabled && self.endpoint_allowed()
    }

    pub fn translation_allowed(&self) -> bool {
        self.translation_enabled && self.endpoint_allowed()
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
            // 线上只用当前组句，不读取用户没有明确提交给服务的应用文本。
            before: 0,
            after: 0,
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
    fn authorizations_are_independent_and_local_is_explicit() {
        let mut cfg = PredictConfig::default();
        assert!(!cfg.prediction_allowed() && !cfg.translation_allowed());
        cfg.enabled = true;
        assert!(cfg.prediction_allowed() && !cfg.translation_allowed());
        cfg.enabled = false;
        cfg.translation_enabled = true;
        assert!(!cfg.prediction_allowed() && cfg.translation_allowed());
        cfg.base_url = "http://127.0.0.1:11434/v1".to_owned();
        assert!(!cfg.translation_allowed());
        cfg.local_service_enabled = true;
        assert!(cfg.translation_allowed());
        assert_eq!((cfg.policy().before, cfg.policy().after), (0, 0));
        for url in [
            "http://localhost:password@example.invalid/v1",
            "http://127.0.0.1:11434/v1?token=secret",
            "file:///tmp/ollama",
        ] {
            cfg.base_url = url.to_owned();
            assert!(!cfg.translation_allowed() && !cfg.is_local_endpoint());
        }
    }

    #[test]
    fn loopback_endpoints_allow_empty_api_key_while_remote_requires_key() {
        for url in [
            "http://127.0.0.1:11434/v1",
            "http://localhost:8080/v1",
            "http://localhost.:8080/v1",
            "http://[::ffff:127.0.0.1]:8080/v1",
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
