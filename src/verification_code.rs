//! Local keyword-aware code extraction; no model or external service is involved.
use regex::Regex;
use std::sync::OnceLock;
fn keywords() -> &'static Regex {
    static VALUE: OnceLock<Regex> = OnceLock::new();
    VALUE.get_or_init(||Regex::new(r"(?i)验证码|驗證碼|校验码|校驗碼|动态码|動態碼|認証コード|確認コード|verification\s+code|security\s+code|authentication\s+code|confirmation\s+code|one[- ]time\s+(?:code|password)|login\s+code|sign[- ]in\s+code|passcode|\botp\b|your\s+code").unwrap())
}
pub fn has_context(text: &str) -> bool {
    keywords().is_match(text)
}
pub fn extract(subject: &str, body: &str) -> Option<String> {
    static TOKENS: OnceLock<Regex> = OnceLock::new();
    let tokens = TOKENS.get_or_init(|| Regex::new(r"[A-Za-z0-9]{4,8}").unwrap());
    let joined = format!(
        "{}\n{}",
        subject,
        body.chars().take(32_000).collect::<String>()
    );
    let text: String = joined
        .chars()
        .map(|c| {
            if ('０'..='９').contains(&c) {
                char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap()
            } else {
                c
            }
        })
        .collect();
    let anchors: Vec<_> = keywords().find_iter(&text).collect();
    let mut best: Option<(usize, String)> = None;
    for token in tokens.find_iter(&text) {
        let code = token.as_str();
        if !code.bytes().any(|c| c.is_ascii_digit()) {
            continue;
        }
        let before = text[..token.start()].chars().next_back();
        let after = text[token.end()..].chars().next();
        if before.is_some_and(|c| c.is_ascii_alphanumeric() || "@_/.".contains(c))
            || after.is_some_and(|c| c.is_ascii_alphanumeric() || "@_/.".contains(c))
        {
            continue;
        }
        let Some(distance) = anchors
            .iter()
            .filter_map(|anchor| {
                let (start, end) = if anchor.end() <= token.start() {
                    (anchor.end(), token.start())
                } else if token.end() <= anchor.start() {
                    (token.end(), anchor.start())
                } else {
                    return None;
                };
                let gap = &text[start..end];
                let count = gap.chars().count();
                if count > 48 || gap.contains(['\r', '\n']) && count > 24 {
                    return None;
                }
                let gap = gap.to_lowercase();
                if [
                    "订单",
                    "訂單",
                    "手机号",
                    "手机号码",
                    "电话",
                    "订单号",
                    "order",
                    "invoice",
                    "phone",
                    "tracking",
                    "金额",
                    "amount",
                    "expires",
                    "分钟",
                    "minutes",
                    "有效期",
                ]
                .iter()
                .any(|word| gap.contains(word))
                {
                    return None;
                }
                Some(count + usize::from(token.end() <= anchor.start()) * 8)
            })
            .min()
        else {
            continue;
        };
        if best.as_ref().is_none_or(|(score, _)| distance < *score) {
            best = Some((distance, code.into()));
        }
    }
    best.map(|(_, code)| code)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_settings_keep_code_previews_enabled_and_allow_disabling() {
        let old: crate::settings::Settings =
            serde_json::from_str(r#"{"island":{"compact_message_mode":"notice"}}"#).unwrap();
        assert!(old.island.compact_verification_codes);
        let disabled: crate::settings::Settings =
            serde_json::from_str(r#"{"island":{"compact_verification_codes":false}}"#).unwrap();
        assert!(!disabled.island.compact_verification_codes);
    }
    #[test]
    fn detects_contextual_codes_and_preserves_case_and_leading_zero() {
        for (subject, body, expected) in [
            ("验证码测试", "你的验证码是 114514", "114514"),
            ("Your verification code: 001234", "", "001234"),
            ("Sign-in", "Your one-time code is A7b9Q2", "A7b9Q2"),
            ("認証コード", "認証コード：１２３４５６", "123456"),
        ] {
            assert_eq!(extract(subject, body).as_deref(), Some(expected));
        }
    }
    #[test]
    fn rejects_unrelated_numbers_phone_addresses_and_order_ids() {
        for (subject, body) in [
            ("订单更新", "订单 123456 已发货"),
            ("验证码服务", "联系电话 13800138000"),
            ("验证码通知", "订单号 123456"),
            ("验证码说明", "2026/11/28"),
            ("Verification code", "Contact user123456@example.com"),
            ("Test", "114514"),
        ] {
            assert!(extract(subject, body).is_none(), "{subject} {body}");
        }
    }
}
