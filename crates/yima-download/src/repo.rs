//! 从哪个仓库下：模型仓库还是词库仓库。支持 ModelScope / Yima 官方 Gitee 与 GitHub / 兼容历史源 / 自定义镜像。

use yima_platform::{DownloadConfig, DownloadMirror};

/// 设了它就只从这个地址下（本机起个静态文件服务测下载用）：Release 附件是 `<地址>/<标签>/<文件>`，仓库里的文件是 `<地址>/<路径>`。
const MIRROR_ENV: &str = "YIMA_DOWNLOAD_MIRROR";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repo {
    Models,
    Dicts,
}

impl Repo {
    fn yima_name(self) -> &'static str {
        match self {
            Self::Models => "yima-models",
            Self::Dicts => "yima-dicts",
        }
    }

    fn compat_name(self) -> &'static str {
        match self {
            Self::Models => "qingjian-models",
            Self::Dicts => "qingjian-dicts",
        }
    }

    fn modelscope_kind(self) -> &'static str {
        match self {
            Self::Models => "models",
            Self::Dicts => "datasets",
        }
    }

    /// Release 附件的地址前缀，后面接 `/<标签>/<文件>`。按缺省 `[download]` 配置解析。
    pub fn release_hosts(self) -> Vec<String> {
        self.release_hosts_for(&DownloadConfig::default())
    }

    /// Release 附件的地址前缀，按 `[download]` 配置解析镜像顺序。
    pub fn release_hosts_for(self, config: &DownloadConfig) -> Vec<String> {
        self.resolve_release_hosts(config, mirror().as_deref())
    }

    /// 仓库 main/master 分支里文件的地址前缀，后面接 `/<路径>`。按缺省 `[download]` 配置解析。
    pub fn raw_hosts(self) -> Vec<String> {
        self.raw_hosts_for(&DownloadConfig::default())
    }

    /// 仓库里文件的地址前缀，按 `[download]` 配置解析镜像顺序。
    pub fn raw_hosts_for(self, config: &DownloadConfig) -> Vec<String> {
        self.resolve_raw_hosts(config, mirror().as_deref())
    }

    fn resolve_release_hosts(
        self,
        config: &DownloadConfig,
        env_mirror: Option<&str>,
    ) -> Vec<String> {
        if let Some(mirror) = env_mirror {
            return vec![mirror.to_owned()];
        }
        let yima = self.yima_name();
        let compat = self.compat_name();
        let kind = self.modelscope_kind();
        match config.mirror {
            DownloadMirror::Custom => {
                if let Some(custom) = config.normalized_custom_mirror() {
                    vec![custom.to_owned()]
                } else {
                    self.auto_release_hosts()
                }
            }
            DownloadMirror::Modelscope => vec![format!(
                "https://modelscope.cn/{kind}/yima/{yima}/resolve/master/releases"
            )],
            DownloadMirror::Gitee => vec![
                format!("https://gitee.com/yima/{yima}/releases/download"),
                format!("https://gitee.com/qingjian-team/{compat}/releases/download"),
            ],
            DownloadMirror::Github => vec![
                format!("https://github.com/Peng52050/{yima}/releases/download"),
                format!("https://github.com/qingjian-team/{compat}/releases/download"),
            ],
            DownloadMirror::Auto => self.auto_release_hosts(),
        }
    }

    fn auto_release_hosts(self) -> Vec<String> {
        let yima = self.yima_name();
        let compat = self.compat_name();
        let kind = self.modelscope_kind();
        vec![
            format!("https://github.com/Peng52050/{yima}/releases/download"),
            format!("https://modelscope.cn/{kind}/yima/{yima}/resolve/master/releases"),
            format!("https://gitee.com/yima/{yima}/releases/download"),
            format!("https://gitee.com/qingjian-team/{compat}/releases/download"),
            format!("https://github.com/qingjian-team/{compat}/releases/download"),
        ]
    }

    fn resolve_raw_hosts(self, config: &DownloadConfig, env_mirror: Option<&str>) -> Vec<String> {
        if let Some(mirror) = env_mirror {
            return vec![mirror.to_owned()];
        }
        let yima = self.yima_name();
        let compat = self.compat_name();
        let kind = self.modelscope_kind();
        match config.mirror {
            DownloadMirror::Custom => {
                if let Some(custom) = config.normalized_custom_mirror() {
                    vec![custom.to_owned()]
                } else {
                    self.auto_raw_hosts()
                }
            }
            DownloadMirror::Modelscope => vec![format!(
                "https://modelscope.cn/{kind}/yima/{yima}/resolve/master"
            )],
            DownloadMirror::Gitee => vec![
                format!("https://gitee.com/yima/{yima}/raw/main"),
                format!("https://gitee.com/qingjian-team/{compat}/raw/main"),
            ],
            DownloadMirror::Github => vec![
                format!("https://raw.githubusercontent.com/Peng52050/{yima}/main"),
                format!("https://raw.githubusercontent.com/qingjian-team/{compat}/main"),
            ],
            DownloadMirror::Auto => self.auto_raw_hosts(),
        }
    }

    fn auto_raw_hosts(self) -> Vec<String> {
        let yima = self.yima_name();
        let compat = self.compat_name();
        let kind = self.modelscope_kind();
        vec![
            format!("https://raw.githubusercontent.com/Peng52050/{yima}/main"),
            format!("https://modelscope.cn/{kind}/yima/{yima}/resolve/master"),
            format!("https://gitee.com/yima/{yima}/raw/main"),
            format!("https://gitee.com/qingjian-team/{compat}/raw/main"),
            format!("https://raw.githubusercontent.com/qingjian-team/{compat}/main"),
        ]
    }
}

fn mirror() -> Option<String> {
    std::env::var(MIRROR_ENV)
        .ok()
        .map(|value| value.trim_end_matches('/').to_owned())
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_mirror_includes_modelscope_yima_and_compat_fallbacks() {
        let cfg = DownloadConfig::default();
        let model_releases = Repo::Models.resolve_release_hosts(&cfg, None);
        assert_eq!(
            model_releases,
            vec![
                "https://github.com/Peng52050/yima-models/releases/download",
                "https://modelscope.cn/models/yima/yima-models/resolve/master/releases",
                "https://gitee.com/yima/yima-models/releases/download",
                "https://gitee.com/qingjian-team/qingjian-models/releases/download",
                "https://github.com/qingjian-team/qingjian-models/releases/download",
            ]
        );
        let dict_raw = Repo::Dicts.resolve_raw_hosts(&cfg, None);
        assert_eq!(
            dict_raw,
            vec![
                "https://raw.githubusercontent.com/Peng52050/yima-dicts/main",
                "https://modelscope.cn/datasets/yima/yima-dicts/resolve/master",
                "https://gitee.com/yima/yima-dicts/raw/main",
                "https://gitee.com/qingjian-team/qingjian-dicts/raw/main",
                "https://raw.githubusercontent.com/qingjian-team/qingjian-dicts/main",
            ]
        );
    }

    #[test]
    fn explicit_mirrors_and_custom_url_resolve_expected_hosts() {
        let mut cfg = DownloadConfig {
            mirror: DownloadMirror::Modelscope,
            ..DownloadConfig::default()
        };
        assert_eq!(
            Repo::Models.resolve_release_hosts(&cfg, None),
            vec!["https://modelscope.cn/models/yima/yima-models/resolve/master/releases"]
        );

        cfg.mirror = DownloadMirror::Gitee;
        assert_eq!(
            Repo::Dicts.resolve_raw_hosts(&cfg, None),
            vec![
                "https://gitee.com/yima/yima-dicts/raw/main",
                "https://gitee.com/qingjian-team/qingjian-dicts/raw/main",
            ]
        );

        cfg.mirror = DownloadMirror::Github;
        assert_eq!(
            Repo::Models.resolve_release_hosts(&cfg, None),
            vec![
                "https://github.com/Peng52050/yima-models/releases/download",
                "https://github.com/qingjian-team/qingjian-models/releases/download",
            ]
        );

        cfg.mirror = DownloadMirror::Custom;
        cfg.custom_mirror_url = "https://cdn.example.com/yima///".to_owned();
        assert_eq!(
            Repo::Dicts.resolve_release_hosts(&cfg, None),
            vec!["https://cdn.example.com/yima"]
        );
        assert_eq!(
            Repo::Dicts.resolve_raw_hosts(&cfg, None),
            vec!["https://cdn.example.com/yima"]
        );

        // 环境变量兜底覆盖配置文件
        assert_eq!(
            Repo::Dicts.resolve_release_hosts(&cfg, Some("http://127.0.0.1:9000")),
            vec!["http://127.0.0.1:9000"]
        );
    }
}
