//! 连通性测试只报告耗时，不返回服务端正文或已配置的凭据。

use std::time::Duration;

/// 连通性测试成功时的结果。
pub struct ConnectionReport {
    /// 从发出到收到回复的时间。
    pub elapsed: Duration,
}
