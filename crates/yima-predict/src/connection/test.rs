//! 云服务连通性测试：偏好设置「云服务」页的「测试连接」按钮用。
//! 起一个线程用当前配置发一条最小的聊天请求，结果经通道回来；调用方在主线程轮询 [`ConnectionTest::poll`]。

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Instant;

use tokio::sync::oneshot;

use super::report::ConnectionReport;
use crate::chat_client::ChatClient;
use crate::config::PredictConfig;
use crate::error::PredictError;
use crate::reply::{self, ReplySchema};

/// 系统提示：告诉模型这只是探活。
const SYSTEM_PROMPT: &str = "你是输入法的连通性测试。";

/// 用户消息：要一个固定的 JSON，回复越短越好。
const USER_PROMPT: &str = "回复 JSON 对象 {\"ok\": true}，不要别的内容。";

/// 回复 token 上限：只要几个字。
const MAX_TOKENS: u32 = 32;

/// 一次进行中的连通性测试。
pub struct ConnectionTest {
    /// 测试线程送回的结果；线程只发一次。
    result: mpsc::Receiver<Result<ConnectionReport, PredictError>>,
    // 丢弃测试句柄时关闭通道，后台立即取消请求。
    _cancel: oneshot::Sender<()>,
}

impl ConnectionTest {
    /// 按配置发起测试。密钥缺失、线程起不来这两种情况当场报错，其余错误从 [`poll`](Self::poll) 回来。
    pub fn start(config: &PredictConfig) -> Result<Self, PredictError> {
        Self::start_with_usage(config, None)
    }

    /// 将实际请求和接口用量累计到壳指定的本机文件。
    pub fn start_with_usage(
        config: &PredictConfig,
        usage_path: Option<PathBuf>,
    ) -> Result<Self, PredictError> {
        Self::start_with_notify(config, usage_path, || {})
    }

    /// 结果可读后通知界面；关闭或取消时丢弃句柄。
    pub fn start_with_notify(
        config: &PredictConfig,
        usage_path: Option<PathBuf>,
        notify: impl FnOnce() + Send + 'static,
    ) -> Result<Self, PredictError> {
        if PredictConfig::endpoint(&config.base_url).is_none() {
            return Err(PredictError::ConnectionUnavailable);
        }
        let api_key = config
            .resolve_api_key()
            .ok_or_else(|| PredictError::MissingApiKey(config.api_key_env.clone()))?;
        let config = config.clone();
        let (sender, result) = mpsc::channel();
        let (cancel, cancelled) = oneshot::channel();
        std::thread::Builder::new()
            .name("yima-connection-test".to_owned())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                let outcome = match runtime {
                    Ok(runtime) => {
                        // HTTP 客户端也可能记录接口返回的错误详情；只在此单线程
                        // 运行时内屏蔽诊断，其他云服务调用不受影响。
                        tracing::subscriber::with_default(
                            tracing::subscriber::NoSubscriber::new(),
                            || {
                                runtime.block_on(async {
                                    tokio::select! {
                                        biased;
                                        _ = cancelled => None,
                                        outcome = run(config, api_key, usage_path) => Some(outcome),
                                    }
                                })
                            },
                        )
                    }
                    Err(_) => Some(Err(PredictError::Runtime(std::io::Error::other(
                        "connection test runtime could not start",
                    )))),
                };
                if let Some(outcome) = outcome
                    && sender.send(outcome).is_ok()
                {
                    notify();
                }
            })?;
        Ok(Self {
            result,
            _cancel: cancel,
        })
    }

    /// 一直等到结果（在自己的线程里等，等到了再去叫醒界面）。请求有超时，不会永远等下去。
    pub fn wait(self) -> Result<ConnectionReport, PredictError> {
        self.result.recv().unwrap_or_else(|_| {
            Err(PredictError::Runtime(std::io::Error::other(
                "connection test thread exited without a result",
            )))
        })
    }

    /// 结果到了就取走；没到返回 `None`。取走之后再调永远是 `None`。
    pub fn poll(&self) -> Option<Result<ConnectionReport, PredictError>> {
        self.result.try_recv().ok()
    }
}

/// 回复的 JSON 形状：`{"ok": true}`。
fn reply_schema() -> ReplySchema {
    ReplySchema::new(
        "connection_test",
        reply::object(serde_json::json!({ "ok": { "type": "boolean" } }), &["ok"]),
    )
}

/// 在测试线程里发固定探活请求；只返回安全错误和计时。
async fn run(
    config: PredictConfig,
    api_key: String,
    usage_path: Option<PathBuf>,
) -> Result<ConnectionReport, PredictError> {
    let client = ChatClient::new(&config, api_key)?.with_usage(usage_path);
    let started = Instant::now();
    client
        .chat(SYSTEM_PROMPT, USER_PROMPT, MAX_TOKENS, &reply_schema())
        .await
        .map_err(|error| match error {
            PredictError::Api(_) | PredictError::Encode(_) => PredictError::ConnectionUnavailable,
            other => other,
        })?;
    Ok(ConnectionReport {
        elapsed: started.elapsed(),
    })
}
