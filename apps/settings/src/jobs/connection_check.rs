//! 设置页的连接测试。只在用户点击测试后发送固定探活文本。
use std::sync::mpsc::{self, Receiver, TryRecvError};

use bamboo_slip::Waker;
use yima_predict::{API_USAGE_FILE, ConnectionTest, PredictConfig, PredictError};

use crate::i18n::{tr, tr_args};

#[derive(Default)]
pub struct CloudTest {
    result: Option<Receiver<String>>,
}

impl CloudTest {
    pub fn running(&self) -> bool {
        self.result.is_some()
    }

    pub fn start(&mut self, config: &PredictConfig, waker: Option<Waker>) -> Result<(), String> {
        if self.running() {
            return Ok(());
        }
        let usage = crate::system::paths::user_dirs().map(|d| d.records().join(API_USAGE_FILE));
        let config = config.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("yima-connection-check".into())
            .spawn(move || {
                let result =
                    ConnectionTest::start_with_usage(&config, usage).and_then(ConnectionTest::wait);
                let message = match result {
                    Ok(r) => tr_args(
                        "cloud_test.ok",
                        &[
                            ("model", &r.model),
                            ("ms", &r.elapsed.as_millis().to_string()),
                        ],
                    ),
                    Err(e) => describe(e),
                };
                let _ = tx.send(message);
                if let Some(waker) = waker {
                    waker.wake();
                }
            })
            .map_err(|e| describe(PredictError::Runtime(e)))?;
        self.result = Some(rx);
        Ok(())
    }

    pub fn finish(&mut self) -> Option<String> {
        let result = match self.result.as_ref()?.try_recv() {
            Ok(s) => s,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => tr("cloud_test.interrupted").to_owned(),
        };
        self.result = None;
        Some(result)
    }
}

fn describe(error: PredictError) -> String {
    match error {
        PredictError::MissingApiKey(_) => tr("cloud_test.no_key").to_owned(),
        PredictError::Timeout(ms) => tr_args("cloud_test.timeout", &[("ms", &ms.to_string())]),
        PredictError::EmptyReply => tr("cloud_test.empty").to_owned(),
        PredictError::BudgetExhausted => tr("cloud_test.budget").to_owned(),
        PredictError::Encode(e) => tr_args("cloud_test.encode", &[("error", &e.to_string())]),
        PredictError::Runtime(e) => tr_args("cloud_test.runtime", &[("error", &e.to_string())]),
        PredictError::Api(_) => tr("cloud_test.unavailable").to_owned(),
    }
}
