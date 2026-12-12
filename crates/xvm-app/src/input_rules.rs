//! 편집기 입력 검증. 숫자와 색상 입력을 저장 가능한 문자열로 바꾼다.

const NUMBER_ERROR: &str = "숫자만 입력할 수 있습니다 (예: 10, -2.5)";
const COLOR_ERROR: &str = "색상은 6자리 16진수입니다 (예: FF6655)";

/// ASCII 숫자가 하나 이상인지.
fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// 앞뒤 공백을 자르고 `^-?\d+(\.\d+)?$`에 맞으면 그 문자열을 돌려준다.
pub fn parse_number_input(input: &str) -> Result<String, String> {
    let s = input.trim();
    let body = s.strip_prefix('-').unwrap_or(s);
    let ok = match body.split_once('.') {
        Some((int, frac)) => is_digits(int) && is_digits(frac),
        None => is_digits(body),
    };
    if ok {
        Ok(s.to_string())
    } else {
        Err(NUMBER_ERROR.to_string())
    }
}

/// 앞뒤 공백을 자르고 `#`, `0x`, `0X` 접두사를 뗀 뒤 6자리 hex면 대소문자 그대로 돌려준다.
pub fn normalize_color_input(input: &str) -> Result<String, String> {
    let s = input.trim();
    let hex = s
        .strip_prefix('#')
        .or_else(|| s.strip_prefix("0x"))
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(hex.to_string())
    } else {
        Err(COLOR_ERROR.to_string())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn number_input_rules() {
        assert_eq!(parse_number_input("10"), Ok("10".to_string()));
        assert_eq!(parse_number_input(" -2.5 "), Ok("-2.5".to_string()));
        assert_eq!(parse_number_input("0.75"), Ok("0.75".to_string()));
        for bad in ["1e5", "abc", "", "1.", ".5", "-", "+1", "1.2.3", "１"] {
            assert_eq!(
                parse_number_input(bad),
                Err(NUMBER_ERROR.to_string()),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn color_input_rules() {
        assert_eq!(normalize_color_input("#ff6655"), Ok("ff6655".to_string()));
        assert_eq!(normalize_color_input("0xA0B0C0"), Ok("A0B0C0".to_string()));
        assert_eq!(normalize_color_input("0XA0B0C0"), Ok("A0B0C0".to_string()));
        assert_eq!(normalize_color_input(" FF6655 "), Ok("FF6655".to_string()));
        for bad in [
            "FF665",
            "GG0000",
            "",
            "#",
            "FF66550",
            "##FF6655",
            "0x#FF6655",
        ] {
            assert_eq!(
                normalize_color_input(bad),
                Err(COLOR_ERROR.to_string()),
                "{bad:?}"
            );
        }
    }
}
