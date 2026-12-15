//! 设置页的连接测试。只在用户点击测试后发送固定探活文本。

use bamboo_slip::Waker;
use yima_predict::{API_USAGE_FILE, ConnectionTest, PredictConfig, PredictError};

use crate::i18n::{tr, tr_args};

#[derive(Default)]
pub struct CloudTest {
    test: Option<ConnectionTest>,
}

impl CloudTest {
    pub fn running(&self) -> bool {
        self.test.is_some()
    }

    pub fn start(&mut self, config: &PredictConfig, waker: Option<Waker>) -> Result<(), String> {
        if self.running() {
            return Ok(());
        }
        let usage = crate::system::paths::user_dirs().map(|d| d.records().join(API_USAGE_FILE));
        self.test = Some(
            ConnectionTest::start_with_notify(config, usage, move || {
                if let Some(waker) = waker {
                    waker.wake();
                }
            })
            .map_err(describe)?,
        );
        Ok(())
    }

    pub fn cancel(&mut self) {
        self.test = None;
    }

    pub fn finish(&mut self) -> Option<String> {
        let result = self.test.as_ref()?.poll()?;
        self.test = None;
        Some(match result {
            Ok(report) => tr_args(
                "cloud_test.ok",
                &[("ms", &report.elapsed.as_millis().to_string())],
            ),
            Err(error) => describe(error),
        })
    }
}

fn describe(error: PredictError) -> String {
    match error {
        PredictError::MissingApiKey(_) => tr("cloud_test.no_key").to_owned(),
        PredictError::Timeout(ms) => tr_args("cloud_test.timeout", &[("ms", &ms.to_string())]),
        PredictError::EmptyReply => tr("cloud_test.empty").to_owned(),
        PredictError::BudgetExhausted => tr("cloud_test.budget").to_owned(),
        PredictError::Encode(_) | PredictError::Api(_) | PredictError::ConnectionUnavailable => {
            tr("cloud_test.unavailable").to_owned()
        }
        PredictError::Runtime(_) => tr("cloud_test.interrupted").to_owned(),
    }
}
