//! 验证码识别与普通数字的边界行为。
use super::detect;

#[test]
fn normalizes_contextual_and_standalone_codes() {
    let message = detect("您的验证码：029-431，请勿分享").unwrap();
    assert_eq!(message.code, "029431");
    assert!(message.contextual);

    let bare = detect(" 0294 3012 ").unwrap();
    assert_eq!(bare.code, "02943012");
    assert!(!bare.contextual);
}

#[test]
fn rejects_fragments_of_longer_identifiers() {
    assert!(detect("订单号 123456").is_none());
    assert!(detect("验证码：1234567890").is_none());
    assert!(detect("verification code: 083026X").is_none());
}
