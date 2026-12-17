mod local_model;
mod zhiyi_tier;

pub use local_model::LocalModel;
pub use zhiyi_tier::ZhiyiTier;

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

/// 模型目录内文件的轻量快照（路径、修改时间、字节数），用于识别原地更新并触发热重载。
pub type ModelFilesStamp = Vec<(PathBuf, Option<SystemTime>, u64)>;

/// 读取模型目录（或单文件模型所在目录）的一级文件快照；目录不存在或不可读返回空。
pub fn model_dir_stamp(path: &Path) -> ModelFilesStamp {
    let dir = if path.is_file() {
        path.parent().unwrap_or(path)
    } else {
        path
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let entry_path = entry.path();
        if let Ok(meta) = entry.metadata()
            && meta.is_file()
        {
            out.push((entry_path, meta.modified().ok(), meta.len()));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// 知意缺省用的那一版：模型仓库清单里的 id，也是下载目录 `models/` 下的子目录名。
const DEFAULT_ZHIYI_MODEL: &str = "zhiyi";

const fn default_max_context_chars() -> usize {
    32
}

const fn default_next_marks_per_page() -> usize {
    1
}

const fn default_mark_reranked() -> bool {
    false
}

fn default_trigger_mode() -> String {
    "hybrid".to_owned()
}

const fn default_pause_delay_ms() -> u64 {
    180
}

const fn default_timeout_ms() -> u64 {
    1500
}

const fn default_threads() -> usize {
    0
}

fn default_device() -> String {
    "cpu".to_owned()
}

fn default_static_lm() -> String {
    "auto".to_owned()
}

fn default_ollama_model() -> String {
    "qwen3:0.6b".to_owned()
}

fn default_ollama_host() -> String {
    "http://127.0.0.1:11434".to_owned()
}

fn default_confidence_gate() -> GateThreshold {
    GateThreshold(3.5)
}
/// L1 静态语言模型置信度短路门控阈值（`0.0` 关闭；默认 `3.5`）。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GateThreshold(pub f32);

impl PartialEq for GateThreshold {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for GateThreshold {}

/// 配置文件 `[model]` 分节：本地整句模型的开关。
///
/// 本地模型在本机给整句候选重新排序或直接造句，全程离线、不联网，与云联想互不影响（本地先出、云端到了另占它自己的格）。
/// 选的模型还没下载时不用模型（Linux 随包带通变）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalModelConfig {
    /// 开着就加载模型、给整句重排或造句。缺省关：只按词库与语言模型排序，最快也最省电。
    pub enabled: bool,

    /// 用哪个模型。
    pub name: LocalModel,

    /// 知意用哪一版：模型仓库清单里的 id（`zhiyi`、`zhiyi-feather`），装在下载目录的 `models/<id>/`。用 [`Self::zhiyi_dir`] 取目录。
    pub zhiyi_model: String,

    /// 知意的档位，别的模型不看。
    pub zhiyi_tier: ZhiyiTier,

    /// 应用读不到光标前文时，这个应用里多少秒内上屏的字还给模型当前文；0 表示一直算。
    pub context_memory_seconds: u64,

    /// 仅主动开启时，空场景使用并更新旧的全局合并个人模型。
    pub scene_global_fallback: bool,

    /// 给本地模型参考的最大光标前文字符数，缺省 32。
    #[serde(default = "default_max_context_chars")]
    pub max_context_chars: usize,

    /// 知意每页最多展示的上下文标点预测数量，缺省 1。
    #[serde(default = "default_next_marks_per_page")]
    pub next_marks_per_page: usize,

    /// 是否标记被本地模型重排置顶的候选，缺省关。
    #[serde(default = "default_mark_reranked")]
    pub mark_reranked: bool,

    /// 触发本地模型重排的节奏：`keystroke`（缺省）/ `pause` / `hybrid`。
    #[serde(default = "default_trigger_mode")]
    pub trigger_mode: String,

    /// 停顿触发等待时间（毫秒），缺省 180。
    #[serde(default = "default_pause_delay_ms")]
    pub pause_delay_ms: u64,

    /// 等待后台模型结果的最长超时时间（毫秒），缺省 1500。
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,

    /// 本地模型推理线程数；0 为自动，非零时夹到 `1..=8`。
    #[serde(default = "default_threads")]
    pub threads: usize,

    /// 推理后端设备：`cpu`（缺省）/ `directml`。
    #[serde(default = "default_device")]
    pub device: String,

    /// 静态三元语言模型策略：`auto`（缺省，full -> lite -> off）/ `full` / `lite` / `off`。
    #[serde(default = "default_static_lm")]
    pub static_lm: String,

    /// L1 置信度短路门控阈值：当 L1 静态语言模型 Top1 与 Top2 对数似然差 ≥ 该值时直接跳过 L2 神经重排；`0.0` 关闭，默认 `3.5`。
    #[serde(default = "default_confidence_gate")]
    pub confidence_gate: GateThreshold,

    /// Rime / 万象 `.gram`（Octagram）语法模型所在文件夹路径；为空时自动探测 `user/models`。
    #[serde(default)]
    pub octagram_dir: String,

    /// 是否启用本地 Ollama / `llama-server` 集成功能。
    #[serde(default)]
    pub ollama_enabled: bool,

    /// 便携版 Ollama 所在文件夹路径（包含 `ollama.exe`）；为空时回退使用系统 PATH 中的 `ollama`。
    #[serde(default)]
    pub ollama_dir: String,

    /// 本地 Ollama 默认拉取与使用的模型名称（如 `qwen3:0.6b`、`qwen2.5:1.5b`）。
    #[serde(default = "default_ollama_model")]
    pub ollama_model: String,

    /// 本地 Ollama 服务地址（默认 `http://127.0.0.1:11434`）。
    #[serde(default = "default_ollama_host")]
    pub ollama_host: String,
}

impl Default for LocalModelConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            name: LocalModel::default(),
            zhiyi_model: DEFAULT_ZHIYI_MODEL.to_owned(),
            zhiyi_tier: ZhiyiTier::default(),
            context_memory_seconds: yima_core::DEFAULT_FRESH_SECONDS,
            scene_global_fallback: false,
            max_context_chars: default_max_context_chars(),
            next_marks_per_page: default_next_marks_per_page(),
            mark_reranked: default_mark_reranked(),
            trigger_mode: default_trigger_mode(),
            pause_delay_ms: default_pause_delay_ms(),
            timeout_ms: default_timeout_ms(),
            threads: default_threads(),
            device: default_device(),
            static_lm: default_static_lm(),
            confidence_gate: default_confidence_gate(),
            octagram_dir: String::new(),
            ollama_enabled: false,
            ollama_dir: String::new(),
            ollama_model: default_ollama_model(),
            ollama_host: default_ollama_host(),
        }
    }
}

impl LocalModelConfig {
    /// 规范化后的触发时机：`keystroke` / `pause` / `hybrid`（缺省）。
    pub fn normalized_trigger_mode(&self) -> &'static str {
        match self.trigger_mode.trim().to_ascii_lowercase().as_str() {
            "keystroke" => "keystroke",
            "pause" => "pause",
            _ => "hybrid",
        }
    }

    /// 规范化后的推理设备：`cpu`（缺省）/ `directml`。
    pub fn normalized_device(&self) -> &'static str {
        match self.device.trim().to_ascii_lowercase().as_str() {
            "directml" => "directml",
            _ => "cpu",
        }
    }

    /// 规范化后的静态三元语言模型策略：`auto`（缺省）/ `full` / `lite` / `off`。
    pub fn normalized_static_lm(&self) -> &'static str {
        match self.static_lm.trim().to_ascii_lowercase().as_str() {
            "full" => "full",
            "lite" => "lite",
            "off" => "off",
            _ => "auto",
        }
    }

    /// 推理线程数：`0` 为自动（返回 `None`），非零夹到 `1..=8`。
    pub fn effective_threads(&self) -> Option<usize> {
        (self.threads > 0).then(|| self.threads.clamp(1, 8))
    }

    /// 两份配置要不要加载同一个模型：开关、选的模型与知意版本一致即可；
    /// 档位、前文长度、线程数与（已退回 CPU 的）device 不必整包重载。
    pub fn loads_same_model(&self, other: &Self) -> bool {
        self.enabled == other.enabled
            && self.name == other.name
            && (self.name != LocalModel::Zhiyi || self.zhiyi_model == other.zhiyi_model)
    }

    /// 选的那一版知意在下载的模型目录 `models` 下的位置；id 不是单独一段名字（带斜杠、`..`、空的）时退回缺省那一版，配置写坏了也读不到模型目录外面。
    pub fn zhiyi_dir(&self, models: &Path) -> PathBuf {
        let id = self.zhiyi_model.as_str();
        let plain = !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
            && id.chars().any(|c| c != '.');
        models.join(if plain { id } else { DEFAULT_ZHIYI_MODEL })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_zhiyi_versions_reloads_only_while_zhiyi_is_chosen() {
        let zhiyi = LocalModelConfig {
            enabled: true,
            name: LocalModel::Zhiyi,
            ..LocalModelConfig::default()
        };
        let feather = LocalModelConfig {
            zhiyi_model: "zhiyi-feather".to_owned(),
            ..zhiyi.clone()
        };
        let tier = LocalModelConfig {
            zhiyi_tier: ZhiyiTier::Accurate,
            ..zhiyi.clone()
        };
        assert!(!zhiyi.loads_same_model(&feather));
        assert!(zhiyi.loads_same_model(&tier));
        let tongbian = |config: &LocalModelConfig| LocalModelConfig {
            name: LocalModel::Tongbian,
            ..config.clone()
        };
        assert!(tongbian(&zhiyi).loads_same_model(&tongbian(&feather)));

        let tuned = LocalModelConfig {
            threads: 4,
            device: "directml".to_owned(),
            ..zhiyi.clone()
        };
        assert!(zhiyi.loads_same_model(&tuned));
    }

    #[test]
    fn legacy_yima_micro_deserializes_as_tongbian_without_feature() {
        let parsed: LocalModelConfig = toml::from_str("name = \"yima-micro\"\n").unwrap();
        #[cfg(not(feature = "yima-micro"))]
        assert_eq!(parsed.name, LocalModel::Tongbian);
        #[cfg(feature = "yima-micro")]
        assert_eq!(parsed.name, LocalModel::YimaMicro);
    }

    #[test]
    fn zhiyi_dir_stays_inside_the_models_folder() {
        let models = Path::new("models");
        let dir = |id: &str| {
            let config = LocalModelConfig {
                zhiyi_model: id.to_owned(),
                ..LocalModelConfig::default()
            };
            config.zhiyi_dir(models)
        };
        assert_eq!(dir("zhiyi-feather"), models.join("zhiyi-feather"));
        for bad in ["", "..", ".", "../zhiyi", "a/b", "a\\b", "/abs"] {
            assert_eq!(dir(bad), models.join(DEFAULT_ZHIYI_MODEL), "{bad}");
        }
    }

    #[test]
    fn auto_tier_round_trips_and_resolves_by_power_state() {
        use yima_core::ChoiceTier;

        let parsed: LocalModelConfig = toml::from_str("zhiyi_tier = \"auto\"\n").unwrap();
        assert_eq!(parsed.zhiyi_tier, ZhiyiTier::Auto);
        assert_eq!(parsed.zhiyi_tier.key(), "auto");
        assert!(
            toml::to_string(&parsed)
                .unwrap()
                .contains("zhiyi_tier = \"auto\"")
        );

        assert_eq!(ZhiyiTier::Auto.resolve(false, false), ChoiceTier::Accurate);
        assert_eq!(ZhiyiTier::Auto.resolve(true, false), ChoiceTier::Balanced);
        assert_eq!(ZhiyiTier::Auto.resolve(false, true), ChoiceTier::Saver);
        assert_eq!(ZhiyiTier::Auto.resolve(true, true), ChoiceTier::Saver);
        assert_eq!(
            ZhiyiTier::Accurate.resolve(true, true),
            ChoiceTier::Accurate
        );
        assert_eq!(ZhiyiTier::Saver.resolve(false, false), ChoiceTier::Saver);
    }

    #[test]
    fn model_dir_stamp_changes_on_in_place_update() {
        let root =
            std::env::temp_dir().join(format!("yima-platform-model-stamp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert!(model_dir_stamp(&root).is_empty());

        std::fs::create_dir_all(&root).unwrap();
        let weights = root.join("hanzhang-tongbian-small.qjm");
        std::fs::write(&weights, b"v1").unwrap();
        let before = model_dir_stamp(&weights);
        assert_eq!(before.len(), 1);
        assert_eq!(before, model_dir_stamp(&root));

        std::fs::write(root.join(".release-tag"), "hanzhang-tongbian-2026-11-20").unwrap();
        std::fs::write(&weights, b"v2-longer").unwrap();
        let after = model_dir_stamp(&root);
        assert_ne!(before, after);
        assert_eq!(after.len(), 2);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn zhiyi_baseline_defaults_and_roundtrip() {
        let def = LocalModelConfig::default();
        assert_eq!(def.max_context_chars, 32);
        assert_eq!(def.next_marks_per_page, 1);
        assert!(!def.mark_reranked);
        assert_eq!(def.trigger_mode, "hybrid");
        assert_eq!(def.confidence_gate, GateThreshold(3.5));
        assert_eq!(def.pause_delay_ms, 180);
        assert_eq!(def.timeout_ms, 1500);
        assert_eq!(def.threads, 0);
        assert_eq!(def.effective_threads(), None);
        assert_eq!(def.device, "cpu");
        assert_eq!(def.static_lm, "auto");

        // 部分配置向后兼容：旧配置文件缺省补齐新字段默认值
        let partial: LocalModelConfig = toml::from_str("enabled = true\n").unwrap();
        assert!(partial.enabled);
        assert_eq!(partial.max_context_chars, 32);
        assert_eq!(partial.pause_delay_ms, 180);
        assert_eq!(partial.timeout_ms, 1500);
        assert_eq!(partial.normalized_trigger_mode(), "hybrid");
        assert_eq!(partial.confidence_gate, GateThreshold(3.5));
        assert_eq!(partial.normalized_device(), "cpu");
        assert_eq!(partial.normalized_static_lm(), "auto");

        // 完整往返序列化与规范化/夹紧校验
        let custom_toml = r#"
enabled = true
name = "zhiyi"
zhiyi_model = "zhiyi-feather"
zhiyi_tier = "accurate"
context_memory_seconds = 90
scene_global_fallback = false
max_context_chars = 64
next_marks_per_page = 2
mark_reranked = true
trigger_mode = "Hybrid"
pause_delay_ms = 240
timeout_ms = 2200
threads = 16
device = "DirectML"
static_lm = "LITE"
"#;
        let parsed: LocalModelConfig = toml::from_str(custom_toml).unwrap();
        assert_eq!(parsed.max_context_chars, 64);
        assert_eq!(parsed.next_marks_per_page, 2);
        assert!(parsed.mark_reranked);
        assert_eq!(parsed.normalized_trigger_mode(), "hybrid");
        assert_eq!(parsed.pause_delay_ms, 240);
        assert_eq!(parsed.timeout_ms, 2200);
        assert_eq!(parsed.effective_threads(), Some(8));
        assert_eq!(parsed.normalized_device(), "directml");
        assert_eq!(parsed.normalized_static_lm(), "lite");

        let serialized = toml::to_string(&parsed).unwrap();
        let roundtrip: LocalModelConfig = toml::from_str(&serialized).unwrap();
        assert_eq!(roundtrip, parsed);

        let min_threads = LocalModelConfig {
            threads: 1,
            ..LocalModelConfig::default()
        };
        assert_eq!(min_threads.effective_threads(), Some(1));
    }
}
