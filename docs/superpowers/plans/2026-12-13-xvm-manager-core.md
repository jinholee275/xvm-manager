# XVM Manager 코어(xc-core · xvm-store · xvm-session) 구현 계획

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `.xc` 파일을 무손실로 파싱·편집·검증하고, 실제 XVM 폴더에 안전하게(충돌 감지·백업·원자적 교체) 저장하는 UI 비의존 Rust 라이브러리 3종을 만든다.

**Architecture:** Cargo 워크스페이스. 의존 방향 `xvm-session → xvm-store → xc-core`. 원문 텍스트는 저장 전까지 바꾸지 않고, 편집은 `(파일, span) → 새 토큰 텍스트` 맵으로만 쌓는다. 저장 시 encode → verify → 충돌 확인 → 백업 → `ReplaceFileW` 순서로 처리한다.

**Tech Stack:** Rust (edition 2024, 설치된 툴체인 1.100.1), `thiserror`, `sha2`, `serde`/`serde_json`, `chrono`, `windows-sys`, dev: `tempfile`.

**Spec:** `docs/superpowers/specs/2026-12-13-xvm-manager-design.md`

**작업 지침:** `AGENTS.md` (문서는 한국어, 커밋 메시지 형식, 쓰기 정책)

**범위:** 스펙 §8 구현 순서의 1~4단계. 5단계(GPUI 스파이크와 `xvm-app`), 실행 모드(§3.5의 `config.toml`, 디버그 샌드박스), `tracing` 로그 파일, 게임 프로세스 감지는 UI 계층이므로 스파이크 결과를 반영해 **별도 계획**으로 작성한다.

## 진행 현황

**상태: 완료 (2026-12-13).** 11개 Task를 모두 구현했고, Task마다 리뷰를 거친 뒤 브랜치 전체 최종 리뷰까지 반영했다. `main`에 머지하고 push했다(`276f61d`). `cargo test --workspace`는 136개 통과, `cargo clippy -D warnings`는 경고 0이다. 작업 중 실제 XVM 폴더의 `xvm.xc` mtime은 기준값 그대로였다.

| Task | 구현 커밋 | 리뷰 수정 커밋 |
|---|---|---|
| 1 워크스페이스, fixture, 렉서 | `ae5910d` | — |
| 2 CST와 노드 경로 | `b602ff8` | — |
| 3 주석 → 설명 | `dbc651e` | — |
| 4 타입 분류와 encode | `7e2c0d0` | `d99d5cc` |
| 5 semantic | `1506d3e` | `327d3dd` |
| 6 verify | `8cdff55` | — |
| 7 root와 backup | `41988f4` | `d74f65e` |
| 8 충돌 감지와 원자적 저장 | `03c5a78` | `e1f6970` |
| 9 프로필 목록과 전환 | `b6a5080` | `a91d4b3`, `23fe78a` |
| 10 세션 편집 | `090899b` | — |
| 11 세션 저장·전환 | `0d42e73` | `4b68741` |
| 최종 리뷰 반영 | — | `29f6714`, `fcedadf`, `92a5b50` |

**계획과 달라진 인터페이스** (실행 중 결정, 코드가 기준이다):
- `BackupStore::begin`이 `&XvmRoot`를 받는다. 백업 manifest에 원본 경로를 남기기 위해서다.
- `BackupSession::close()`를 추가했다. 저장이 실패하면 빈 백업 폴더를 지운다.
- `StoreError::Save(Box<SaveError>)`로 타입 순환을 끊었다. `StoreError::BadBootFile`, `VerifyError::EditTargetMismatch`, `SessionError::SwitchedBackupIncomplete`를 추가했다.
- `SaveReport.backup_error`를 추가했다. `ParseError`는 `From<LexError>` 대신 `ParseError::from_lex(src, &e)`로 만든다.
- `SaveError::Io`에 `original_untouched` 필드가 있다.
- `$ref` 사용처 간선은 상속 키 단위로 만든다.
- 저장 후 Fingerprint의 sha와 길이는 디스크를 다시 읽은 값이 아니라 쓴 바이트에서 계산한다.
- 백업 폴더 이름은 UTC 시간이다.

## Global Constraints

- 개발·자동 테스트는 실제 폴더 `C:\Games\World_of_Tanks_ASIA\res_mods\configs\xvm`를 **절대 수정하지 않는다**. 테스트는 `tests/fixtures/` 또는 그 사본(`tempfile::TempDir`)만 연다. 실제 폴더는 Task 1의 fixture 복사(읽기)에만 쓴다. 기준 mtime: `xvm.xc` = `2026-10-14 21:19:06.050339900 +0900`
- `unwrap`/`expect`는 테스트 밖에서 쓰지 않는다. 워크스페이스 lint로 `clippy::unwrap_used = "deny"`, `clippy::expect_used = "deny"`를 걸고, 통합 테스트 파일은 맨 위에 `#![allow(clippy::unwrap_used, clippy::expect_used)]`를 둔다.
- 오류 타입은 계층별로 `thiserror`로 정의한다.
- 저장 시 편집 span 밖 바이트(BOM, CRLF/LF 포함)는 원본과 바이트 단위로 같아야 한다.
- 원래 토큰 종류를 유지한다: 문자열 `"100"`은 문자열로, 숫자 `100`은 숫자로 쓰고, 색상은 `0x`/`#` 접두사와 16진수 대소문자를 유지한다.
- 끝 쉼표는 렉서가 허용하되 생성하지 않는다.
- 백업 위치는 호출자가 넘긴 디렉터리이고(앱에서는 `%APPDATA%\XvmManager\backups`), 보존은 최근 50회와 첫 스냅샷이다.
- `py_macro/`의 `.py` 파일은 읽지도 쓰지도 않는다.
- 커밋하는 fixture는 XVM 공식 `default` 프로필과 `xvm.xc`뿐이다. 타인이 만든 프로필은 `tests/fixtures/local/`에만 두고 커밋하지 않는다(`.gitignore`에 이미 등록됨). 테스트는 그 폴더가 없으면 건너뛴다.

**실측 사실 (스펙 §2 보정):** `default/*.xc`는 BOM 없이 CRLF, `windfury`와 `flemishpiotr`는 BOM과 CRLF, 루트 `xvm.xc`는 BOM 없이 LF다. 스펙 표의 "BOM, CRLF"는 모든 파일에 해당하지 않으므로 세 조합을 모두 보존해야 한다. `$ref`는 `{ "path": … }`와 `{ "file": "minimap.xc", "path": "minimap" }` 두 형태가 있다. `xvm.xc`의 루트 값은 객체가 아니라 매크로 하나다. 배열 요소로도 매크로가 온다.

## Review Focus

1. **BOM+CRLF 파일 (windfury 등):** 커밋되는 `default`에는 BOM이 없다. 직접 만든 `tests/fixtures/synthetic/bom_crlf.xc`로 렉스, 편집, verify, 저장 후 BOM과 CRLF가 남는지 확인한다 → Task 1, 6, 8
2. **게임이 파일을 잠근 상태에서 저장 (공유 위반):** 재시도한 뒤에도 실패하면 `SaveError::Locked`를 내고, 원본 바이트는 그대로이며 임시 파일도 남지 않아야 한다 → Task 8
3. **`"`, `\`, 줄바꿈, 한글이 든 문자열 편집:** 이스케이프 후 다시 파싱한 값이 입력과 같아야 한다 → Task 4, 6
4. **파싱 실패 파일 (잘린 파일):** 그 파일만 읽기 전용이 되어 편집을 거부하고, 나머지 파일은 정상 로드된다 → Task 10
5. **원래 값으로 되돌린 편집:** 같은 값으로 다시 바꾸면 dirty가 사라지고, 저장해도 그 파일은 쓰지 않는다 → Task 10, 11

---

## 파일 구조

```
Cargo.toml                         워크스페이스, 공통 lint
tests/fixtures/xvm/xvm.xc          default를 가리키도록 바꾼 부트 파일
tests/fixtures/xvm/default/*.xc    XVM 공식 default 프로필 46개 (바이트 그대로)
tests/fixtures/synthetic/*.xc      직접 작성한 경계 사례 (BOM+CRLF, 파싱 실패)
crates/xc-core/src/
  lib.rs        모듈 공개, Span
  lexer.rs      Token/TokenKind, lex(), unescape(), parse_macro()
  cst.rs        Document/Node/Value/Member, NodePath, parse()
  comments.rs   Descriptions, extract()
  encode.rs     ValueType/classify(), NewValue, encode_value()
  semantic.rs   Workspace, Location, resolve(), analyze(), inherited()
  verify.rs     Edit, apply_edits(), verify()
crates/xc-core/tests/fixtures_roundtrip.rs
crates/xvm-store/src/
  lib.rs, error.rs (StoreError, SaveError)
  root.rs       XvmRoot
  backup.rs     BackupStore, BackupSession
  save.rs       Fingerprint, read_with_fingerprint(), save_file()
  profile.rs    ProfileInfo, list_profiles(), active_profile(), plan_switch(), switch_profile()
crates/xvm-store/tests/common/mod.rs   fixture를 TempDir로 복사
crates/xvm-session/src/
  lib.rs, error.rs (SessionError)
  session.rs    Session, LoadedFile, 편집·undo/redo·검색·diff
  save.rs       Session::save(), SaveReport, reload, switch_profile
crates/xvm-session/tests/common/mod.rs
```

---

### Task 1: 워크스페이스, fixture, 렉서

**Files:**
- Create: `Cargo.toml`, `crates/xc-core/Cargo.toml`, `crates/xc-core/src/lib.rs`, `crates/xc-core/src/lexer.rs`
- Create: `tests/fixtures/xvm/xvm.xc`, `tests/fixtures/xvm/default/*.xc`, `tests/fixtures/synthetic/bom_crlf.xc`
- Test: `crates/xc-core/src/lexer.rs` (단위), `crates/xc-core/tests/fixtures_roundtrip.rs`

**Interfaces:**
- Produces:
  - `pub struct Span { pub start: usize, pub end: usize }` (바이트 오프셋, 반열린 구간, `Copy + Eq + Ord + Hash + Debug`) — `lib.rs`
  - `pub enum TokenKind { Bom, Whitespace, LineComment, BlockComment, String, Number, True, False, Null, LBrace, RBrace, LBracket, RBracket, Colon, Comma, Macro }`
  - `pub struct Token { pub kind: TokenKind, pub span: Span }`
  - `pub fn lex(src: &str) -> Result<Vec<Token>, LexError>`: 토큰 span들이 `0..src.len()`을 빈틈없이 순서대로 덮는다. `Whitespace`는 개행을 포함한다.
  - `pub fn unescape(raw_with_quotes: &str) -> Result<String, LexError>`: `\" \\ \/ \b \f \n \r \t \uXXXX`
  - `pub struct MacroRef { pub file: Option<String>, pub path: String }`, `pub fn parse_macro(token_text: &str) -> Result<MacroRef, LexError>`: `${"p"}`는 `file=None`, `${"f":"p"}`는 `file=Some`. `${`·`:`·`}` 주변 공백을 허용한다.
  - `#[derive(thiserror::Error)] pub struct LexError { pub offset: usize, pub kind: LexErrorKind }` (`UnterminatedString`, `UnterminatedComment`, `UnterminatedMacro`, `BadEscape`, `UnexpectedChar(char)`, `BadMacro`)

- [x] **Step 1: 워크스페이스 뼈대**

루트 `Cargo.toml`: `[workspace] resolver = "3"`, `members = ["crates/*"]`, `[workspace.package] edition = "2024"`, `[workspace.lints.clippy] unwrap_used = "deny"`, `expect_used = "deny"`. 각 크레이트에 `[lints] workspace = true`를 둔다. 의존성은 `cargo add`로 추가해 현재 버전을 쓴다(`xc-core`: `thiserror`).
Run: `cargo build` → 성공

- [x] **Step 2: fixture 복사 (실제 폴더는 읽기만)**

```bash
SRC="/c/Games/World_of_Tanks_ASIA/res_mods/configs/xvm"
mkdir -p tests/fixtures/xvm/default tests/fixtures/synthetic
cp "$SRC"/default/*.xc tests/fixtures/xvm/default/
cp "$SRC"/xvm.xc tests/fixtures/xvm/xvm.xc
sed -i 's#\${"windfury/@xvm.xc":"."}#${"default/@xvm.xc":"."}#' tests/fixtures/xvm/xvm.xc
cmp "$SRC"/default/hangar.xc tests/fixtures/xvm/default/hangar.xc && echo SAME
grep -c 'default/@xvm.xc' tests/fixtures/xvm/xvm.xc
```
Expected: `SAME`, 그다음 `1`. 46개 파일이 생긴다. `git add` 후 `git diff --cached --stat`에서 CRLF 경고가 없어야 한다(`.gitattributes`의 `*.xc -text`).
`bom_crlf.xc`는 직접 만든다: BOM + CRLF, `/** 파일 설명 */`, 위 주석, 같은 줄 뒤 주석, `"url": "https://a//b"`, `${ "x.y" }`, `"c": "0xA0b0C0"`, `"n": "100"`, `"k": 10.4`를 담는다. 편집기가 BOM을 지우지 않도록 `printf '\xef\xbb\xbf…\r\n'` 스크립트로 만든다.

- [x] **Step 3: 렉서 단위 테스트 작성**

```rust
#[test] fn string_with_double_slash_is_not_comment()  // lex(r#""url": "https://modxvm.com/""#) → [String, Colon, Whitespace, String]
#[test] fn macro_whitespace_variants()  // 각 입력의 parse_macro 결과가 기대값과 같다
    // `${"S"}`→(None,"S"), `${ "S" }`, `${"S"      }`, `${ "S":"T" }`→(Some("S"),"T"), `${"f.xc":"."}`→(Some("f.xc"),".")
#[test] fn bom_and_crlf_are_tokens()  // "\u{feff}{\r\n}" → [Bom, LBrace, Whitespace("\r\n"), RBrace]
#[test] fn block_and_line_comments()   // "/** a */ // b\n1" → [BlockComment, Whitespace, LineComment, Whitespace, Number]
#[test] fn unescape_handles_all_escapes()  // unescape(r#""a\"b\\c\nd\u0041""#) == "a\"b\\c\ndA"
#[test] fn unterminated_string_reports_offset() // lex("\"abc") → Err(kind=UnterminatedString, offset=0)
```

- [x] **Step 4: 실패 확인** — Run: `cargo test -p xc-core lexer` → 컴파일 실패 (`lex` 미정의)

- [x] **Step 5: `lex`, `unescape`, `parse_macro`를 `lexer.rs`에 구현** — 수작업 스캐너로 만든다. 문자열을 먼저 인식해야 문자열 안의 `//`를 주석으로 오인하지 않는다. `LineComment` span은 개행을 포함하지 않는다. 숫자는 `-?\d+(\.\d+)?([eE][+-]?\d+)?`이다. `${`부터 짝이 맞는 `}`까지가 `Macro` 토큰 하나이고, 그 안의 문자열은 이스케이프를 고려해 건너뛴다.

- [x] **Step 6: fixture 커버리지 테스트** (`tests/fixtures_roundtrip.rs`)

```rust
fn fixture_files() -> Vec<PathBuf>  // <repo>/tests/fixtures/{xvm,synthetic}/**/*.xc, 그리고 local/이 있으면 local/**/*.xc도 포함 (parse_fail_*.xc는 제외)
#[test] fn every_fixture_lexes_with_contiguous_spans() {
    // 파일마다: bytes → String::from_utf8 → lex Ok
    // tokens.iter().map(|t| &src[t.span.start..t.span.end]).collect::<String>() == src  (바이트 동일)
    // assert!(files.len() >= 48)
}
```
`<repo>`는 `Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")`이다.

- [x] **Step 7: 통과 확인** — Run: `cargo test -p xc-core` → PASS. Run: `cargo clippy --workspace --all-targets -- -D warnings` → 경고 0

- [x] **Step 8: 커밋** — `git add Cargo.toml Cargo.lock crates tests && git commit -m "feat(xc-core): 워크스페이스, fixture, 무손실 렉서"`

---

### Task 2: CST와 노드 경로

**Files:**
- Create: `crates/xc-core/src/cst.rs`
- Modify: `crates/xc-core/src/lib.rs`, `crates/xc-core/tests/fixtures_roundtrip.rs`

**Interfaces:**
- Consumes: `lex`, `Token`, `TokenKind`, `Span`, `unescape`, `parse_macro`, `MacroRef` (Task 1)
- Produces:
  - `pub enum Seg { Key(String), Index(usize) }`, `pub struct NodePath(pub Vec<Seg>)` (`Clone + Eq + Ord + Hash`)
    - `Display`: `hangar.combatIntelligence.showPopUpMessages`, 배열은 `a.b[0]`, 루트는 빈 문자열
    - `pub fn from_dotted(s: &str) -> NodePath`: XVM 경로용. `"."`과 `""`는 루트, 그 밖에는 `.`으로 나눈 Key들이다.
    - `pub fn is_prefix_of(&self, other: &NodePath) -> bool`, `pub fn child(&self, seg: Seg) -> NodePath`
  - `pub enum Scalar { String(String), Number, Bool(bool), Null }` (String은 unescape한 값)
  - `pub enum Value { Object(Vec<Member>), Array(Vec<Node>), Scalar(Scalar), Macro(MacroRef) }`
  - `pub struct Node { pub value: Value, pub span: Span }` (스칼라와 매크로는 토큰 span, 컨테이너는 `{`부터 `}`까지)
  - `pub struct Member { pub key: String, pub key_span: Span, pub value: Node }`
  - `pub struct Document { pub src: String, pub tokens: Vec<Token>, pub root: Node }`
    - `pub fn get(&self, path: &NodePath) -> Option<&Node>` (매크로는 따라가지 않는다)
    - `pub fn walk(&self) -> Vec<(NodePath, &Node)>` (전위 순회, 루트 포함)
    - `pub fn text(&self, span: Span) -> &str`
  - `pub fn parse(src: &str) -> Result<Document, ParseError>`, `ParseError { pub offset: usize, pub line: usize, pub column: usize, pub message: String }` (`LexError`도 이 타입으로 변환한다. line과 column은 1부터 센다)

- [x] **Step 1: 실패하는 테스트**

```rust
#[test] fn parses_object_array_scalars_and_paths() {
    let d = parse(r#"{ "a": { "b": [true, "x", ${"c.d"}] }, "n": 10.4 }"#).unwrap();
    assert!(matches!(d.get(&p("a.b[0]")).unwrap().value, Value::Scalar(Scalar::Bool(true))));
    assert!(matches!(&d.get(&p("a.b[2]")).unwrap().value, Value::Macro(m) if m.path == "c.d" && m.file.is_none()));
    assert_eq!(d.text(d.get(&p("n")).unwrap().span), "10.4");
}   // p()는 테스트 헬퍼: Display 형식을 NodePath로 바꾼다
#[test] fn root_may_be_a_macro() { /* parse("/** c */\n\n${\"default/@xvm.xc\":\".\"}\n") → root가 Value::Macro */ }
#[test] fn trailing_comma_is_accepted() { /* parse("{\"a\":1,}") Ok */ }
#[test] fn error_has_line_and_column() { /* parse("{\n  \"a\": }") → Err, line == 2 */ }
#[test] fn ref_object_is_plain_member() { /* "$ref": {"path":"def.x"}의 키가 "$ref"인 Member로 나온다 */ }
```
`fixtures_roundtrip.rs`에 추가: `#[test] fn every_fixture_parses()`는 모든 fixture에서 `parse` Ok이고 `walk().len() > 1`이다(xvm.xc는 `>= 1`).

- [x] **Step 2: 실패 확인** — Run: `cargo test -p xc-core` → 컴파일 실패

- [x] **Step 3: `parse`를 구현한다** — trivia(Bom/Whitespace/Comment)를 건너뛰는 재귀 하강 파서다. 원문과 토큰은 `Document`에 그대로 둔다(무손실). 그래서 직렬화는 `src` 자체이고 별도 printer가 없다.

- [x] **Step 4: 통과 확인** — Run: `cargo test -p xc-core` → PASS

- [x] **Step 5: 커밋** — `feat(xc-core): 무손실 CST와 노드 경로`

---

### Task 3: 주석 → 설명

**Files:**
- Create: `crates/xc-core/src/comments.rs`
- Test: 같은 파일의 단위 테스트 + `fixtures_roundtrip.rs`

**Interfaces:**
- Consumes: `Document`, `NodePath`, `Token` (Task 1–2)
- Produces: `pub struct Descriptions { pub file: Option<String>, pub by_path: HashMap<NodePath, String> }`, `pub fn extract(doc: &Document) -> Descriptions`

규칙:
- **위 주석:** 멤버 키 토큰 바로 앞의 연속된 `LineComment`. 사이에는 개행 하나와 들여쓰기 공백만 허용하고, 빈 줄이 끼면 끊는다. 이전 멤버의 같은 줄 뒤 주석은 위 주석에 넣지 않는다.
- **같은 줄 뒤 주석:** 멤버 값 뒤에 (쉼표와) 공백만 있고 같은 줄에 오는 `LineComment`
- 둘 다 있으면 `위 주석\n뒤 주석` 순서로 합친다. 각 줄은 `//`를 떼고 trim한다.
- **주석 처리된 코드는 제외:** trim한 본문이 `"`, `{`, `}`, `[`, `]`, `$` 중 하나로 시작하는 줄은 버린다.
- **파일 설명:** 루트 값 앞의 첫 `BlockComment`가 `/**`로 시작하면, 각 줄의 앞쪽 `*`와 공백을 떼고 빈 줄을 정리한 텍스트

- [x] **Step 1: 실패하는 테스트**

```rust
#[test] fn above_and_trailing_comments() {
    let src = "{\r\n  // 위 설명\r\n  \"a\": \"100\",  // 매우 나쁨\r\n  \"b\": 1\r\n}";
    // by_path["a"] == "위 설명\n매우 나쁨";  by_path에 "b" 없음
}
#[test] fn commented_out_code_is_excluded() {
    // "{\n  //  { \"value\": 500, \"color\": 1 },\n  // 진짜 설명\n  \"a\": 1\n}" → by_path["a"] == "진짜 설명"
}
#[test] fn blank_line_breaks_above_block() { /* "// x\n\n\"a\"" 에서 a의 설명 없음 */ }
#[test] fn file_header_block_comment() { /* "/**\r\n * Parameters for hangar.\r\n */\r\n{}" → file == Some("Parameters for hangar.") */ }
#[test] fn url_in_string_is_not_trailing_comment() { /* "{\"u\": \"https://x\"}" → by_path 비어 있음 */ }
```
fixture 테스트: `default/hangar.xc`에서 `extract(...).file.is_some()`이고, `by_path`에 `hangar.` 아래 키가 1개 이상 있다. 정확한 키는 구현할 때 fixture를 열어 실제 주석이 달린 키로 고정한다.

- [x] **Step 2: 실패 확인** → **Step 3: `extract` 구현** → **Step 4: `cargo test -p xc-core` PASS**
- [x] **Step 5: 커밋** — `feat(xc-core): 주석을 키 설명으로 추출`

---

### Task 4: 타입 분류와 encode

**Files:**
- Create: `crates/xc-core/src/encode.rs`

**Interfaces:**
- Consumes: `Document`, `Node`, `TokenKind` (Task 1–2)
- Produces:
  - `pub enum ValueType { Bool, Number { quoted: bool }, Color, Text, Null, Macro, Container }`
  - `pub fn classify(doc: &Document, node: &Node) -> ValueType`
    - `true/false`는 Bool, 숫자 토큰은 `Number{quoted:false}`
    - 문자열이 `^-?\d+(\.\d+)?$`이면 `Number{quoted:true}`
    - 문자열이 정확히 `^(0x|#)[0-9A-Fa-f]{6}$`이면 Color (`{{`가 섞이면 Text)
    - 그 밖의 문자열은 Text
  - `pub enum NewValue { Bool(bool), Number(String), Text(String), Color(String /* 6자리 hex, 접두사 없음 */) }`
  - `pub fn encode_value(old_token_text: &str, new: &NewValue) -> Result<String, EncodeError>`: 반환값은 그 자리에 들어갈 토큰 원문이다
  - `EncodeError`: `TypeMismatch { expected: ValueType }`, `InvalidNumber(String)`, `InvalidColor(String)`

규칙: 원래 토큰 종류를 바꾸지 않는다. bool 토큰에는 Bool만 받고, 숫자 토큰에는 Number만 받는다(따옴표 없이 쓴다). 문자열 토큰에 Number를 주면 `"…"`로 쓴다. Color는 원래 접두사를 쓰고, 원래 hex에 영문자가 있으면 그 대소문자를 따르며, 없으면 대문자로 쓴다. Text는 `\` → `\\`, `"` → `\"`, 개행 → `\n`, CR → `\r`, 탭 → `\t`로 바꾸고, 한글을 포함한 비ASCII 문자는 그대로 둔다.

- [x] **Step 1: 실패하는 테스트**

```rust
#[test] fn quoted_number_stays_string()   { assert_eq!(encode_value("\"100\"", &NewValue::Number("90".into())).unwrap(), "\"90\""); }
#[test] fn bare_number_stays_number()     { assert_eq!(encode_value("100", &NewValue::Number("10.5".into())).unwrap(), "10.5"); }
#[test] fn bool_token()                   { assert_eq!(encode_value("true", &NewValue::Bool(false)).unwrap(), "false"); }
#[test] fn bool_rejects_text()            { assert!(matches!(encode_value("true", &NewValue::Text("x".into())), Err(EncodeError::TypeMismatch{..}))); }
#[test] fn invalid_number()               { assert!(encode_value("1", &NewValue::Number("1e".into())).is_err()); }
#[test] fn color_keeps_prefix_and_case()  {
    assert_eq!(encode_value("\"0xF4EFE8\"", &NewValue::Color("ff6655".into())).unwrap(), "\"0xFF6655\"");
    assert_eq!(encode_value("\"#a0b0c0\"",  &NewValue::Color("FF6655".into())).unwrap(), "\"#ff6655\"");
}
#[test] fn text_escapes_and_korean()      { assert_eq!(encode_value("\"a\"", &NewValue::Text("한\"글\\\n".into())).unwrap(), r#""한\"글\\\n""#); }
#[test] fn classify_rules() { /* "0xF4EFE8"→Color, "#FF6655"→Color, "{{py:x}}#FF6655"→Text, "100"→Number{quoted:true}, 100→Number{quoted:false}, ${"a"}→Macro, {}→Container */ }
```

- [x] **Step 2: 실패 확인** → **Step 3: 구현** → **Step 4: PASS**
- [x] **Step 5: 커밋** — `feat(xc-core): 토큰 종류를 보존하는 encode와 타입 분류`

---

### Task 5: semantic (참조 해석, 역참조, `$ref` 상속)

**Files:**
- Create: `crates/xc-core/src/semantic.rs`

**Interfaces:**
- Consumes: `Document`, `Node`, `Value`, `MacroRef`, `NodePath` (Task 2)
- Produces:
  - `pub struct Location { pub file: String, pub path: NodePath }` (`file`은 프로필 폴더 기준 파일 이름. 예: `"hangar.xc"`)
  - `pub struct Workspace { pub docs: BTreeMap<String, Document> }` (파싱에 성공한 파일만 담는다)
  - `pub fn resolve(&self, at: &Location) -> Result<(Location, &Node), ResolveError>`: 경로를 내려가는 도중이든 도착한 뒤든 `Value::Macro`를 만나면 대상으로 이동하고, 최종 비매크로 노드를 반환한다. 파일이 없는 매크로는 같은 파일의 루트를 기준으로 경로를 해석한다. 경로 `"."`은 그 파일의 루트다.
  - `pub enum ResolveError { MissingFile(String), MissingPath(Location), Cycle(Vec<Location>), Escape(String) }`: 파일 이름에 `..`, `/`, `\`가 있으면 `Escape`다.
  - `pub struct RefEdge { pub from: Location, pub to: Location }` (`to`는 최종 해석 위치)
  - `pub struct Semantic { pub edges: Vec<RefEdge>, pub diagnostics: Vec<(Location, ResolveError)> }`
  - `pub fn analyze(&self) -> Semantic`: 모든 문서의 모든 Macro 노드를 해석한다.
  - `impl Semantic { pub fn usages(&self, target: &Location) -> usize }`: `edge.to`가 target과 같거나 target의 조상인 간선의 수다. 단, `from.file == "@xvm.xc"`인 간선은 세지 않는다(프로필 조립용 참조라 모든 값이 1로 보이게 되기 때문).
  - `pub struct Inherited { pub key: String, pub source: Location }`
  - `pub fn inherited(&self, at: &Location) -> Vec<Inherited>`: `at`의 객체에 `"$ref": { "path", "file"? }`가 있으면 대상 객체의 키 중 로컬에 없는 키를 돌려준다. 대상도 `$ref`를 가지면 재귀로 따라가고, 키 순서는 대상 객체의 순서를 따른다. `$ref`가 없으면 빈 Vec이다.

- [x] **Step 1: 실패하는 테스트** — 메모리 안에 문서 몇 개를 만들어 `Workspace`를 구성한다.

```rust
#[test] fn resolves_cross_file_and_same_file() {
    // "@xvm.xc": {"hangar": ${"hangar.xc":"hangar"}}
    // "hangar.xc": {"def": {"c": "0x112233"}, "hangar": {"x": ${"def.c"}, "y": 1}}
    // resolve(hangar.xc, hangar.x) → (hangar.xc, def.c)
    // resolve(@xvm.xc, hangar.y) → (hangar.xc, hangar.y)   // 경로 도중의 매크로를 통과
}
#[test] fn usages_counts_exact_and_ancestor_but_not_xvm_root() {
    // 위 구성에 "hangar.xc"의 "z": ${"def"} 추가 → usages(hangar.xc, def.c) == 2 (x 직접, z 조상)
}
#[test] fn cycle_and_missing_are_diagnostics() {
    // "a.xc": {"p": ${"q"}, "q": ${"p"}, "m": ${"nope.xc":"x"}} → analyze().diagnostics에 Cycle 1개 이상, MissingFile("nope.xc") 1개
}
#[test] fn parent_dir_reference_is_escape() { /* ${"../x.xc":"a"} → ResolveError::Escape */ }
#[test] fn inherited_keys_follow_ref_chain() {
    // "t.xc": {"def": {"base": {"a":1,"b":2}, "mid": {"$ref":{"path":"def.base"}, "b":3, "c":4}},
    //          "x": {"$ref":{"path":"def.mid"}, "c":5}}
    // inherited(t.xc, x) → [("a", def.base), ("b", def.mid)] (순서 유지), c는 로컬
}
#[test] fn ref_with_file() { /* {"$ref": {"file":"m.xc","path":"minimap"}} */ }
```
fixture 테스트(`fixtures_roundtrip.rs`): `tests/fixtures/xvm/default`의 모든 파일로 Workspace를 만들고 `analyze()` 결과의 `diagnostics`가 비어 있어야 한다. 비어 있지 않으면 진단 목록을 출력해 원인을 확인하고, XVM 해석 규칙을 고친다(테스트를 완화하지 않는다).

- [x] **Step 2: 실패 확인** → **Step 3: 구현** (스펙상 규모가 작으므로 선형 탐색으로 충분하다. 순환 감지는 방문 스택으로 한다) → **Step 4: PASS**
- [x] **Step 5: 커밋** — `feat(xc-core): 참조 해석, 역참조 인덱스, $ref 상속`

---

### Task 6: verify (편집 적용과 3중 검증)

**Files:**
- Create: `crates/xc-core/src/verify.rs`

**Interfaces:**
- Consumes: `parse`, `Document`, `NodePath`, `Span` (Task 2), `encode_value` (Task 4, 테스트에서만)
- Produces:
  - `pub struct Edit { pub path: NodePath, pub span: Span, pub new_text: String }`
  - `pub fn apply_edits(src: &str, edits: &[Edit]) -> Result<String, VerifyError>`: span 순으로 정렬하고, 겹치면 `Overlap`
  - `pub fn verify(original: &Document, edits: &[Edit], new_src: &str) -> Result<Document, VerifyError>`
    1. `new_src`가 파싱된다 (`Parse(ParseError)`)
    2. 편집 span 밖의 바이트가 원본과 같다. 원본과 새 텍스트를 편집 구간 단위로 이어 맞춰 비교한다 (`OutsideBytesChanged { offset }`)
    3. 두 문서의 `walk()` 결과에서 경로 집합이 같고(`StructureChanged`), 편집 경로를 뺀 모든 스칼라 경로의 값(`Scalar`·`MacroRef`)이 같으며(`UnexpectedChange(NodePath)`), 편집 경로의 새 노드 원문이 `new_text`와 같다
  - `VerifyError` 변형: `Overlap`, `Parse(ParseError)`, `OutsideBytesChanged { offset: usize }`, `StructureChanged`, `UnexpectedChange(NodePath)`

- [x] **Step 1: 실패하는 테스트**

```rust
#[test] fn valid_edit_passes_and_preserves_bom_crlf() {
    // tests/fixtures/synthetic/bom_crlf.xc 를 읽는다. "n" 토큰을 "\"90\""로 바꾸는 Edit
    // apply → verify Ok; new.starts_with('\u{feff}'); new.matches("\r\n").count() == src.matches("\r\n").count()
}
#[test] fn edit_that_breaks_syntax_is_rejected() { /* new_text = "\"unterminated" → Parse */ }
#[test] fn edit_that_changes_structure_is_rejected() { /* new_text = "{\"x\":1}" → StructureChanged */ }
#[test] fn tampered_outside_byte_is_rejected() { /* apply 후 다른 위치 1바이트를 바꾼 new_src → OutsideBytesChanged */ }
#[test] fn overlapping_edits_rejected() {}
#[test] fn escaped_text_roundtrips() {
    // encode_value("\"a\"", Text("한\"글\\\n줄")) 결과로 편집 → verify Ok, 새 문서의 Scalar::String == "한\"글\\\n줄"
}
```

- [x] **Step 2: 실패 확인** → **Step 3: 구현** → **Step 4: `cargo test -p xc-core` PASS, `cargo clippy --workspace --all-targets -- -D warnings` 통과**
- [x] **Step 5: 커밋** — `feat(xc-core): 편집 적용과 재파싱·범위·의미 검증`

---

### Task 7: xvm-store — root와 backup

**Files:**
- Create: `crates/xvm-store/Cargo.toml`, `src/lib.rs`, `src/error.rs`, `src/root.rs`, `src/backup.rs`, `tests/common/mod.rs`, `tests/root_backup.rs`

**Interfaces:**
- Consumes: 없음 (xc-core는 Task 9에서 쓴다)
- Produces:
  - `pub struct XvmRoot` — `pub fn open(path: &Path) -> Result<Self, StoreError>` (canonicalize하고 `xvm.xc`가 있어야 한다), `pub fn path(&self) -> &Path`, `pub fn resolve(&self, rel: &str) -> Result<PathBuf, StoreError>`
    - `rel`은 `/` 구분 상대 경로다(예: `"default/hangar.xc"`, `"xvm.xc"`). 절대 경로, `..` 구성요소, 드라이브 접두사가 있으면 `StoreError::OutsideRoot`다. 파일이 있으면 canonicalize한 결과가, 없으면 부모를 canonicalize한 결과가 루트 아래여야 한다.
  - `pub struct BackupStore` — `pub fn new(dir: PathBuf) -> Self`
    - `pub fn ensure_initial_snapshot(&self, root: &XvmRoot) -> Result<bool, StoreError>`: `dir/initial/`이 없으면 루트 아래 모든 `.xc`를 상대 경로를 유지해 복사하고(`py_macro/`는 제외), `manifest.json`을 쓴 뒤 `true`를 반환한다. 이미 있으면 `false`다.
    - `pub fn begin(&self) -> Result<BackupSession, StoreError>`: `dir/<YYYYMMDD-HHMMSS-mmm>/`을 만든다(로컬 시간, 이미 있으면 `-1`, `-2`를 붙인다)
  - `pub struct BackupSession` — `pub fn record(&mut self, rel: &str, bytes: &[u8]) -> Result<(), StoreError>`, `pub fn finish(self) -> Result<PathBuf, StoreError>` (manifest를 쓰고 `prune(50)`을 호출한다)
  - manifest.json: `{ "created": "<RFC3339>", "root": "<루트 경로>", "entries": [ { "path": "default/hangar.xc", "sha256": "<hex>" } ] }`
  - `pub fn prune(&self, keep: usize) -> Result<(), StoreError>`: `initial`을 뺀 타임스탬프 폴더를 이름순으로 정렬해 최근 `keep`개만 남긴다
  - `StoreError` (thiserror): `OutsideRoot(String)`, `NotXvmRoot(PathBuf)`, `Io { path: PathBuf, source: io::Error }`, 그 밖에 Task 8과 9에서 추가하는 변형
- 의존성: `thiserror`, `sha2`, `serde`(derive), `serde_json`, `chrono`; dev: `tempfile`
- `tests/common/mod.rs`: `pub fn temp_xvm() -> (TempDir, PathBuf)`는 `<repo>/tests/fixtures/xvm`를 임시 디렉터리로 재귀 복사하고 그 경로를 돌려준다.

- [x] **Step 1: 실패하는 테스트**

```rust
#[test] fn resolve_rejects_escape() {
    // root.resolve("../x.xc"), resolve("C:/Windows/x"), resolve("default/../../x") → Err(OutsideRoot)
    // root.resolve("default/hangar.xc") Ok, starts_with(root.path())
}
#[test] fn open_requires_xvm_xc() { /* 빈 TempDir → NotXvmRoot */ }
#[test] fn initial_snapshot_once() {
    // ensure → true, initial/default/hangar.xc 바이트 == 원본, initial/xvm.xc 존재; 두 번째 ensure → false
}
#[test] fn backup_session_writes_manifest_with_hash() {
    // begin, record("default/hangar.xc", b"abc"), finish → manifest.entries[0].sha256 == sha256("abc") hex
}
#[test] fn prune_keeps_latest_50_and_initial() {
    // initial + 이름이 정렬되는 가짜 타임스탬프 폴더 55개 생성 후 prune(50) → 51개 남음, 가장 오래된 5개 삭제
}
```

- [x] **Step 2: 실패 확인** → **Step 3: 구현** → **Step 4: `cargo test -p xvm-store` PASS**
- [x] **Step 5: 커밋** — `feat(xvm-store): 루트 경계 검사와 백업 저장소`

---

### Task 8: xvm-store — 충돌 감지와 원자적 저장

**Files:**
- Create: `crates/xvm-store/src/save.rs`, `crates/xvm-store/tests/save.rs`
- Modify: `crates/xvm-store/Cargo.toml` (`windows-sys`, features `Win32_Foundation`, `Win32_Storage_FileSystem`)

**Interfaces:**
- Consumes: `XvmRoot::resolve`, `BackupSession::record` (Task 7)
- Produces:
  - `pub struct Fingerprint { pub sha256: [u8; 32], pub len: u64, pub mtime: SystemTime }` (`Clone + Eq + Debug`)
  - `pub fn read_with_fingerprint(root: &XvmRoot, rel: &str) -> Result<(Vec<u8>, Fingerprint), StoreError>`
  - `pub fn save_file(root: &XvmRoot, rel: &str, expected: &Fingerprint, new_bytes: &[u8], backup: &mut BackupSession) -> Result<Fingerprint, SaveError>`
    1. 현재 파일을 다시 읽어 `expected`와 비교한다. 다르면 `Conflict`
    2. `backup.record(rel, 현재 바이트)`
    3. 같은 폴더의 `<파일명>.xvm-tmp`에 쓰고 `sync_all`
    4. `ReplaceFileW(target, tmp, null, REPLACEFILE_IGNORE_MERGE_ERRORS, …)`를 호출한다. 실패하면 대안으로 `MoveFileExW(tmp, target, MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)`를 쓴다. 공유 위반(32)과 잠금 위반(33)이면 100ms 간격으로 최대 5회 재시도한다.
    5. 실패하면 임시 파일을 지우고, 성공하면 새 Fingerprint를 반환한다.
  - `pub enum SaveError { Conflict { rel: String }, Locked { rel: String }, Store(StoreError), Io { rel: String, source: io::Error } }`
  - `impl SaveError { pub fn original_untouched(&self) -> bool }`: 교체 전 실패와 `ReplaceFileW`/`MoveFileExW` 실패는 원본을 보존하므로 `true`다. 교체 후 대상이 원본과도 새 바이트와도 다르다는 것을 확인한 경우에만 `false`이고, 이때는 `Io`에 그 사실을 담는다.

- [x] **Step 1: 실패하는 테스트** (`temp_xvm()` 사본 사용)

```rust
#[test] fn save_replaces_bytes_and_returns_new_fingerprint() {}
#[test] fn external_change_is_conflict_and_file_untouched() {
    // read_with_fingerprint 후 fs::write로 파일 변경 → save_file Err(Conflict), 파일 내용 == 외부 변경 내용, .xvm-tmp 없음
}
#[test] fn locked_file_reports_locked_and_original_intact() {
    // std::os::windows::fs::OpenOptionsExt::share_mode(0)으로 대상을 연 채 save_file
    // → Err, original_untouched() == true; 핸들을 닫은 뒤 바이트 == 원본; .xvm-tmp 없음
    // (share_mode(0)이면 1단계 재읽기에서 이미 실패할 수 있다. 그 경우도 Locked로 보고한다)
}
#[test] fn bom_crlf_bytes_written_exactly() {
    // synthetic/bom_crlf.xc 를 사본 루트의 default/에 넣고, 그 바이트에서 토큰 하나만 바꿔 저장 → 읽은 바이트 == 기대 바이트
}
#[test] fn backup_recorded_before_replace() { /* finish한 manifest에 rel이 있고 백업 파일 == 저장 전 바이트 */ }
```

- [x] **Step 2: 실패 확인** → **Step 3: 구현** (`unsafe` 블록은 Win32 호출 한 곳에만 두고 `// SAFETY:` 주석을 단다) → **Step 4: `cargo test -p xvm-store` PASS**
- [x] **Step 5: 커밋** — `feat(xvm-store): 충돌 감지와 ReplaceFileW 원자적 저장`

---

### Task 9: xvm-store — 프로필 목록과 전환

**Files:**
- Create: `crates/xvm-store/src/profile.rs`, `crates/xvm-store/tests/profile.rs`
- Modify: `crates/xvm-store/Cargo.toml` (`xc-core` 경로 의존성)

**Interfaces:**
- Consumes: `xc_core::lexer::{lex, parse_macro, TokenKind}`, `XvmRoot`, `read_with_fingerprint`, `save_file`, `BackupStore` (Task 1, 7, 8)
- Produces:
  - `pub struct ProfileInfo { pub name: String }`
  - `pub fn list_profiles(root: &XvmRoot) -> Result<Vec<ProfileInfo>, StoreError>`: `@xvm.xc`가 있는 바로 아래 하위 폴더를 이름순으로 나열한다
  - `pub fn active_profile(xvm_xc_src: &str) -> Result<String, StoreError>`: 주석이 아닌 `Macro` 토큰이 정확히 1개이고 그 경로가 `<name>/@xvm.xc`이면 `name`을 돌려준다
  - `pub fn plan_switch(xvm_xc_src: &str, target: &str) -> Result<String, StoreError>`: 그 매크로 안의 첫 문자열 토큰만 `"<target>/@xvm.xc"`로 바꾼 전체 텍스트를 돌려준다. 나머지 바이트는 그대로다.
  - `pub fn switch_profile(root: &XvmRoot, backups: &BackupStore, target: &str) -> Result<(), StoreError>`: 목록에 있는 프로필인지 검증한 뒤 `plan_switch`로 만든 텍스트를 `save_file("xvm.xc", …)`로 저장한다(자체 `BackupSession`을 쓴다)
  - 추가할 `StoreError` 변형: `ActiveMacroCount(usize)`, `UnknownProfile(String)`, `InvalidProfileName(String)` (`/`, `\`, `..`, 빈 문자열), `Save(SaveError)`

- [x] **Step 1: 실패하는 테스트**

```rust
#[test] fn lists_profiles() { /* temp_xvm()에 default를 alt로 복사하고 @xvm.xc 없는 폴더도 만든다 → ["alt","default"] */ }
#[test] fn active_from_fixture() { /* fixture xvm.xc → "default" (헤더 블록 주석 안의 ${...} 예시는 세지 않음) */ }
#[test] fn zero_macros_rejected() { /* "/** c */\n// ${\"a/@xvm.xc\":\".\"}\n" → ActiveMacroCount(0) */ }
#[test] fn two_macros_rejected()  { /* 활성 매크로 2개 → ActiveMacroCount(2) */ }
#[test] fn plan_switch_changes_only_path_token() {
    // 결과 == src.replacen("\"default/@xvm.xc\"", "\"alt/@xvm.xc\"", 1) (LF 유지)
}
#[test] fn switch_rejects_unknown_and_bad_names() { /* "nope" → UnknownProfile, "../x" → InvalidProfileName */ }
#[test] fn switch_writes_and_backs_up() { /* switch_profile(alt) 후 active_profile(읽은 xvm.xc) == "alt", 백업 manifest에 "xvm.xc" */ }
```

- [x] **Step 2: 실패 확인** → **Step 3: 구현** → **Step 4: `cargo test -p xvm-store` PASS**
- [x] **Step 5: 커밋** — `feat(xvm-store): 프로필 목록과 활성 프로필 전환`

---

### Task 10: xvm-session — 로드, 편집, undo/redo, 검색, diff

**Files:**
- Create: `crates/xvm-session/Cargo.toml`, `src/lib.rs`, `src/error.rs`, `src/session.rs`, `tests/common/mod.rs`, `tests/editing.rs`
- Create: `tests/fixtures/synthetic/parse_fail_truncated.xc` (`{ "a": { "b": 1 ` 처럼 잘린 파일. 커밋한다. Task 1 커버리지 테스트는 `parse_fail_*`를 건너뛴다)

**Interfaces:**
- Consumes: xc-core 전체 (Task 1–6), `XvmRoot`, `BackupStore`, `read_with_fingerprint`, `Fingerprint`, `active_profile` (Task 7–9)
- Produces:
  - `pub struct LoadedFile { pub name: String, pub text: String, pub fingerprint: Fingerprint, pub doc: Result<Document, ParseError>, pub descriptions: Descriptions }`
    - `name`은 프로필 폴더 기준(`"hangar.xc"`), 디스크 상대 경로는 `"<profile>/<name>"`이다
    - UTF-8이 아니면 `doc = Err(ParseError{ message: "UTF-8이 아닙니다", .. })`, `text`는 빈 문자열
  - `pub struct Session` — 필드는 비공개
    - `pub fn open(root: XvmRoot, backups: BackupStore) -> Result<Session, SessionError>`: 첫 스냅샷을 만들고, `xvm.xc`에서 활성 프로필을 찾고, 그 폴더의 `*.xc`를 모두 로드한 뒤 `Workspace`와 `Semantic`을 만든다
    - `pub fn profile(&self) -> &str`, `pub fn files(&self) -> impl Iterator<Item = &LoadedFile>`(이름순), `pub fn semantic(&self) -> &Semantic`, `pub fn workspace(&self) -> &Workspace`
    - `pub fn set_value(&mut self, file: &str, path: &NodePath, new: NewValue) -> Result<(), SessionError>`
      - 파싱 실패 파일이면 `ReadOnlyFile`, 경로가 없으면 `NoSuchPath`, `classify`가 `Macro`/`Container`/`Null`이면 `NotEditable`, encode 오류면 `Encode`
      - 상속 키는 로컬 노드가 없으므로 `NoSuchPath`가 된다(별도 처리 없음)
      - 편집 키는 `(file, node.span)`이다. 새 텍스트가 원본 토큰과 같으면 pending에서 제거하고, 다르면 pending에 넣는다. 이전 값(pending 텍스트 또는 없음)과 새 값을 `Change`로 undo 스택에 쌓고 redo 스택을 비운다.
    - `pub fn undo(&mut self) -> bool`, `pub fn redo(&mut self) -> bool`
    - `pub fn pending_text(&self, file: &str, path: &NodePath) -> Option<&str>`, `pub fn pending_count(&self) -> usize`, `pub fn dirty_files(&self) -> BTreeSet<String>`
    - `pub fn search(&self, query: &str) -> Vec<Location>`: 대소문자를 무시하고 경로 문자열 또는 설명에 query가 든 노드를 파일 이름순, 경로 순서로 돌려준다
    - `pub fn diff_preview(&self) -> Vec<FileDiff>`, `pub struct FileDiff { pub file: String, pub changes: Vec<ValueChange> }`, `pub struct ValueChange { pub path: NodePath, pub old_text: String, pub new_text: String }`
  - `SessionError` (thiserror): `Store(StoreError)`, `ReadOnlyFile(String)`, `NoSuchPath(Location)`, `NotEditable(Location)`, `Encode(EncodeError)`, `Dirty`

- [x] **Step 1: 실패하는 테스트** (`temp_xvm()` 사본, `BackupStore::new(tempdir)`)

```rust
#[test] fn opens_default_profile_with_all_files() { /* profile()=="default", files().count()==46, 모든 doc Ok */ }
#[test] fn edit_marks_dirty_and_disk_untouched() {
    // hangar.xc의 bool 키 하나를 반전 → dirty_files == {"hangar.xc"}, pending_count == 1, 디스크 바이트 불변
}
#[test] fn undo_redo_cycle() { /* set → undo (pending 0, dirty 비어 있음) → redo (pending 1); undo 후 새 set은 redo 스택을 비움 (redo()==false) */ }
#[test] fn setting_original_value_clears_dirty() { /* 반전 후 원래 값으로 다시 set → pending_count == 0; undo 한 번이면 다시 1 */ }
#[test] fn macro_and_container_not_editable() { /* @xvm.xc의 hangar(매크로) → NotEditable; hangar.xc의 hangar 객체 → NotEditable */ }
#[test] fn parse_failed_file_is_read_only_others_load() {
    // 사본 default/에 parse_fail_truncated.xc 복사 → open Ok, 그 파일 doc.is_err(), set_value → ReadOnlyFile, 다른 파일 편집 Ok
}
#[test] fn search_by_key_and_description() { /* 키 이름 일부로 hangar.xc 경로가 찾아지고, 그 키 설명의 단어로도 찾아진다 */ }
#[test] fn diff_preview_lists_old_and_new_tokens() { /* old_text == "true", new_text == "false" */ }
```
구체적인 키 이름은 fixture `default/hangar.xc`를 열어 실제로 있고 설명이 달린 bool 키로 정한다.

- [x] **Step 2: 실패 확인** → **Step 3: 구현** → **Step 4: `cargo test -p xvm-session` PASS**
- [x] **Step 5: 커밋** — `feat(xvm-session): 편집 맵, undo/redo, 검색, diff 미리보기`

---

### Task 11: xvm-session — 저장, 충돌 시 다시 불러오기, 프로필 전환

**Files:**
- Create: `crates/xvm-session/src/save.rs`, `crates/xvm-session/tests/saving.rs`

**Interfaces:**
- Consumes: `apply_edits`, `verify`, `Edit`, `VerifyError` (Task 6), `BackupStore::begin`, `save_file`, `SaveError` (Task 7–8), `xvm_store::switch_profile` (Task 9), `Session` (Task 10)
- Produces:
  - `pub fn save(&mut self) -> SaveReport`: dirty 파일마다 pending을 `Edit`으로 바꾸고 `apply_edits` → `verify` → `save_file` 순서로 처리한다. 백업 세션은 저장 한 번에 하나이고, 끝에 `finish`한다. 성공한 파일은 pending, undo, redo에서 그 파일 항목을 지우고 다시 로드한다(text, fingerprint, doc, descriptions). 실패한 파일은 pending을 그대로 둔다. 마지막에 `Workspace`와 `Semantic`을 다시 만든다.
  - `pub struct SaveReport { pub results: Vec<(String, FileSaveResult)> }`, `pub enum FileSaveResult { Saved, Conflict, VerifyFailed(VerifyError), Failed { message: String, original_untouched: bool } }`
    - `impl SaveReport { pub fn has_conflict(&self) -> bool; pub fn all_saved(&self) -> bool }`
  - `pub fn reload_discarding(&mut self) -> Result<(), SessionError>`: 모든 편집과 undo/redo를 버리고 디스크에서 다시 로드한다
  - `pub fn switch_profile(&mut self, target: &str) -> Result<(), SessionError>`: dirty면 `Dirty`. 아니면 store의 `switch_profile`을 부른 뒤 새 프로필을 로드한다. 사용자 확인은 UI 책임이다.

- [x] **Step 1: 실패하는 테스트**

```rust
#[test] fn save_writes_only_edited_token() {
    // bool 하나 반전 → save → all_saved; 새 디스크 바이트 == 원본에서 그 토큰만 바꾼 것; pending 0; 백업 manifest에 "default/hangar.xc"
}
#[test] fn conflict_keeps_edits_and_disk() {
    // 편집 후 외부에서 파일 변경 → save → has_conflict; pending_count == 1; 디스크 == 외부 변경 내용
    // reload_discarding → pending 0, 다시 읽은 text == 외부 변경 내용
}
#[test] fn unchanged_files_are_not_written() { /* 원래 값으로 되돌린 파일은 save해도 mtime·바이트가 그대로이고 results에 없음 */ }
#[test] fn multi_file_save_partial_failure() {
    // 두 파일 편집, 한 파일만 외부 변경 → 하나는 Saved, 하나는 Conflict; 실패 파일의 pending만 남음
}
#[test] fn switch_profile_blocked_when_dirty_then_works() {
    // alt 프로필 추가; 편집 상태에서 switch → Err(Dirty); undo 후 switch("alt") Ok, profile()=="alt"
}
#[test] fn saved_value_semantics_rebuilt() { /* 매크로가 가리키는 값을 저장한 뒤 workspace().resolve 결과에 새 값이 보인다 */ }
```

- [x] **Step 2: 실패 확인** → **Step 3: 구현** → **Step 4: 전체 확인**

Run: `cargo test --workspace` → PASS
Run: `cargo clippy --workspace --all-targets -- -D warnings` → 경고 0
Run: `ls -l --time-style=full-iso "/c/Games/World_of_Tanks_ASIA/res_mods/configs/xvm/xvm.xc" "/c/Games/World_of_Tanks_ASIA/res_mods/configs/xvm/default/hangar.xc"` → `xvm.xc`의 mtime이 Global Constraints의 기준값과 같다(실제 폴더 미수정 확인)

- [x] **Step 5: 커밋** — `feat(xvm-session): 검증·백업 후 저장, 충돌 처리, 프로필 전환`

---

## 다음 계획 (이 문서 범위 밖)

`docs/superpowers/plans/<날짜>-xvm-manager-app.md`: GPUI 스파이크(한글 IME 조합 입력, gpui와 gpui-component 커밋 쌍 고정) → `xvm-app` 화면(sidebar, tree_view, editors, diff_preview, status), `config.toml`과 실행 모드, `tracing` 로그, `WorldOfTanks.exe` 감지 배너, 한글 오류 메시지 변환, 수동 체크리스트.

### 코어 구현에서 앱 계획으로 넘긴 항목 (최종 리뷰 결과)

- `FileSaveResult`마다 한글 사용자 메시지를 하나로 정리한다. 지금은 `Conflict`와 `VerifyFailed`에 "원본 파일은 변경되지 않았습니다" 문구가 없다.
- "영향받는 곳 N개"를 화면에 보여 주기 전에 `Semantic::usages()`를 고친다. `$ref`로 상속한 키의 원본 값이 매크로일 때 그 키를 상속한 객체가 개수에서 빠진다.
- 백업 폴더(`%APPDATA%\XvmManager\backups`)는 반드시 XVM 루트 밖에 둔다. 루트 안에 두면 첫 스냅샷이 자기 자신을 복사한다.
- 매크로 안의 파일 이름은 대소문자를 구분해 비교한다. Windows와 XVM은 구분하지 않으므로, 다른 사람이 만든 프로필에서 MissingFile 진단이 잘못 나올 수 있다.
- 프로필 전환 UI에는 `list_profiles` 결과만 보여 준다. 목록에 없는 이름으로 전환하면 `UnknownProfile`이 아니라 선로드 단계의 Io 오류가 난다.
