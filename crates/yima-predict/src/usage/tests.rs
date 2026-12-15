//! 以临时文件验证请求统计只保存计数与用量。

use super::{API_USAGE_FILE, ApiUsageHours, ApiUsageStats};

#[test]
fn usage_tracks_known_unknown_failed_and_unresolved_separately() {
    let dir = std::env::temp_dir().join(format!("yima-usage-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(API_USAGE_FILE);
    assert_eq!(ApiUsageStats::load(&path).unwrap().requests, 0);
    for _ in 0..4 {
        ApiUsageStats::record_request(&path);
    }
    let response = serde_json::json!({
        "usage": {
            "prompt_tokens": 8, "completion_tokens": 4,
            "prompt_tokens_details": { "cached_tokens": 3 }
        },
        "content": "not stored"
    });
    ApiUsageStats::record_response(&path, Some(&response));
    ApiUsageStats::record_response(&path, Some(&serde_json::json!({})));
    ApiUsageStats::record_response(&path, None);

    let stats = ApiUsageStats::load(&path).unwrap();
    assert_eq!(stats.requests, 4);
    assert_eq!(stats.responses, 2);
    assert_eq!(stats.failures, 1);
    assert_eq!(stats.unreported_usage, 2);
    assert_eq!(stats.unresolved_requests(), 1);
    assert_eq!(
        (stats.input_tokens, stats.output_tokens, stats.total_tokens),
        (8, 4, 12)
    );
    assert_eq!(stats.cached_input_tokens, 3);
    assert!(
        !std::fs::read_to_string(&path)
            .unwrap()
            .contains("not stored")
    );
    assert_eq!(
        ApiUsageHours::load(&dir)
            .unwrap()
            .hours
            .values()
            .map(|h| h.requests)
            .sum::<u64>(),
        3
    );
    std::fs::remove_dir_all(dir).unwrap();
}
