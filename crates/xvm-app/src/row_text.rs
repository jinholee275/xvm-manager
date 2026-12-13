//! 트리 행에 보일 글자. GPUI 없이 테스트한다.

use xc_core::{Location, unescape};

use crate::i18n::Catalog;
use crate::input_rules::normalize_color_input;

/// 변경된 행 표시.
const DIRTY_MARK: &str = "●";
/// null 행에 보일 글자.
pub const NULL_TEXT: &str = "null";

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

/// 값의 원본 파일과 경로를 표시한다.
pub fn inherited_text(cat: &Catalog, source: &Location) -> String {
    cat.fmt(
        "inherited_from",
        &[("file", &source.file), ("path", &source.path.to_string())],
    )
}

/// `"$ref → {file:}{path}"`. 파일이 있으면 `파일:` 접두를 붙인다.
pub fn ref_source_text(cat: &Catalog, file: Option<&str>, path: &str) -> String {
    let location = file.map_or_else(|| path.to_owned(), |file| format!("{file}:{path}"));
    cat.fmt("ref_source", &[("location", &location)])
}

/// `"영향받는 곳 {n}개"`
pub fn usages_text(cat: &Catalog, n: usize) -> String {
    cat.fmt("row_usages", &[("n", &n.to_string())])
}

/// 색상 표시값(`0xRRGGBB`/`#RRGGBB`)을 견본용 `0xRRGGBB` 정수로 바꾼다.
pub fn color_rgb(display: &str) -> Option<u32> {
    let hex = normalize_color_input(display).ok()?;
    u32::from_str_radix(&hex, 16).ok()
}

/// 두 표시값이 같은 RGB를 가리키는지 확인한다.
pub fn same_color(a: &str, b: &str) -> bool {
    color_rgb(a).is_some_and(|rgb| color_rgb(b) == Some(rgb))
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

/// 여러 줄 입력창에서 표시값을 손실 없이 편집할 수 있는지 확인한다.
pub fn multiline_editable(display: &str) -> bool {
    display.contains(['\n', '\t']) && !display.contains('\r')
}

/// 따옴표를 벗긴 값에서 첫 번째 비지 않은 줄을 보여 준다.
/// 그 뒤에 비지 않은 줄이 더 있을 때만 "…"를 붙인다.
pub fn multiline_first_line(token: &str) -> String {
    let display = display_value(token);
    let mut lines = display.split(['\r', '\n']);
    let Some(first) = lines.by_ref().map(str::trim).find(|line| !line.is_empty()) else {
        return String::new();
    };
    if lines.any(|line| !line.trim().is_empty()) {
        format!("{first}…")
    } else {
        first.to_owned()
    }
}
