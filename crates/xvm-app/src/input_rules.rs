//! 편집기 입력 검증. 숫자와 색상 입력을 저장 가능한 문자열로 바꾼다.

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InputError {
    #[error("invalid number")]
    Number,
    #[error("invalid color")]
    Color,
}

impl InputError {
    pub fn message(self, cat: &crate::i18n::Catalog) -> &str {
        cat.ui(match self {
            Self::Number => "input_invalid_number",
            Self::Color => "input_invalid_color",
        })
    }
}

/// ASCII 숫자가 하나 이상인지.
fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// 앞뒤 공백을 자르고 `^-?\d+(\.\d+)?$`에 맞으면 그 문자열을 돌려준다.
pub fn parse_number_input(input: &str) -> Result<String, InputError> {
    let s = input.trim();
    let body = s.strip_prefix('-').unwrap_or(s);
    let ok = match body.split_once('.') {
        Some((int, frac)) => is_digits(int) && is_digits(frac),
        None => is_digits(body),
    };
    if ok {
        Ok(s.to_string())
    } else {
        Err(InputError::Number)
    }
}

/// 앞뒤 공백을 자르고 `#`, `0x`, `0X` 접두사를 뗀 뒤 6자리 hex면 대소문자 그대로 돌려준다.
pub fn normalize_color_input(input: &str) -> Result<String, InputError> {
    let s = input.trim();
    let hex = s
        .strip_prefix('#')
        .or_else(|| s.strip_prefix("0x"))
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(hex.to_string())
    } else {
        Err(InputError::Color)
    }
}

/// 입력창 이벤트 종류(`InputEvent`를 GPUI 없이 나타낸 것).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorEvent {
    Change,
    Enter,
    Focus,
    Blur,
}

/// `commit_decision`의 결과. `pending`은 다음 이벤트에 넘길 "조합이 끝나면 확정" 표시다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommitDecision {
    pub commit: bool,
    pub pending: bool,
}

/// 입력창 값을 지금 확정할지 정한다.
///
/// - Enter·Blur: 조합 중이 아니고 값이 바뀌었으면 확정한다. 조합 중 Blur는 건너뛰고
///   `pending`을 세운다(조합이 끝나면 Change만 오기 때문이다).
/// - Change: `pending`이 서 있고, 조합이 끝났고, 포커스가 없을 때만 확정한다.
///   입력 중(포커스 있음)의 Change로는 확정하지 않는다.
/// - Focus: 다시 편집을 시작하므로 `pending`을 지운다.
///
/// `changed`는 입력창 글자가 마지막으로 넣은 글자와 다른지다. 바뀌지 않았으면 확정하지 않는다.
pub fn commit_decision(
    ev: EditorEvent,
    composing: bool,
    focused: bool,
    pending: bool,
    changed: bool,
) -> CommitDecision {
    match ev {
        EditorEvent::Enter | EditorEvent::Blur if composing => CommitDecision {
            commit: false,
            pending: pending || ev == EditorEvent::Blur,
        },
        EditorEvent::Enter | EditorEvent::Blur => CommitDecision {
            commit: changed,
            pending: false,
        },
        EditorEvent::Change if pending && !composing && !focused => CommitDecision {
            commit: changed,
            pending: false,
        },
        EditorEvent::Change => CommitDecision {
            commit: false,
            pending,
        },
        EditorEvent::Focus => CommitDecision {
            commit: false,
            pending: false,
        },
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
            assert_eq!(parse_number_input(bad), Err(InputError::Number), "{bad:?}");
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
                Err(InputError::Color),
                "{bad:?}"
            );
        }
    }
}
