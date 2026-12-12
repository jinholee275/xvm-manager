//! 트리 행에 보일 글자. GPUI 없이 테스트한다.

use xc_core::{Location, unescape};

use crate::input_rules::normalize_color_input;

/// 변경된 행 표시.
const DIRTY_MARK: &str = "●";
/// null 행에 보일 글자.
pub const NULL_TEXT: &str = "null";
/// 매크로 행의 [원본으로 이동] 버튼 글자.
pub const GO_TO_SOURCE: &str = "원본으로 이동";

/// 편집기에 보일 값. 문자열 토큰은 이스케이프를 풀고(따옴표 제외), 나머지는 원문 그대로다.
/// 풀 수 없는 문자열 토큰은 원문을 그대로 보인다.
pub fn display_value(token: &str) -> String {
    if token.starts_with('"') {
        unescape(token).unwrap_or_else(|_| token.to_string())
    } else {
        token.to_string()
    }
}

/// 행 이름. 변경되면 뒤에 `●`를 붙인다.
pub fn row_label(label: &str, dirty: bool) -> String {
    if dirty {
        format!("{label} {DIRTY_MARK}")
    } else {
        label.to_string()
    }
}

/// `"⤷ {label} = {preview}"`
pub fn macro_text(label: &str, preview: &str) -> String {
    format!("⤷ {label} = {preview}")
}

/// `"(상속됨 · $ref {source.path})"`
pub fn inherited_text(source: &Location) -> String {
    format!("(상속됨 · $ref {})", source.path)
}

/// `"$ref → {file:}{path}"`. 파일이 있으면 `파일:` 접두를 붙인다.
pub fn ref_source_text(file: Option<&str>, path: &str) -> String {
    match file {
        Some(f) => format!("$ref → {f}:{path}"),
        None => format!("$ref → {path}"),
    }
}

/// `"영향받는 곳 {n}개"`
pub fn usages_text(n: usize) -> String {
    format!("영향받는 곳 {n}개")
}

/// 색상 표시값(`0xRRGGBB`/`#RRGGBB`)을 견본용 `0xRRGGBB` 정수로 바꾼다.
pub fn color_rgb(display: &str) -> Option<u32> {
    let hex = normalize_color_input(display).ok()?;
    u32::from_str_radix(&hex, 16).ok()
}

/// 0.0~1.0 RGB를 접두사 없는 대문자 6자리 hex로 바꾼다. 범위 밖 값은 잘라 낸다.
pub fn rgb_hex(r: f32, g: f32, b: f32) -> String {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("{:02X}{:02X}{:02X}", byte(r), byte(g), byte(b))
}

/// 한 줄 입력창으로 손실 없이 편집할 수 있는지. 한 줄 입력창은 줄바꿈과 탭을 지운다.
pub fn is_single_line(s: &str) -> bool {
    !s.contains(['\n', '\r', '\t'])
}
