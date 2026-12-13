# XVM Manager v1.3 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 여러 줄 문자열을 창에서 편집하고, 값 하나를 가리키는 매크로를 그 자리의 고정값으로 풀어 편집할 수 있게 한다. v1.2에서 미룬 결함 5건도 고친다.

**Architecture:**
- 코어(`xc-core`)에 "매크로를 값으로 푸는 편집"을 명시적으로 허용하는 검사 함수를 덧붙인다.
- 세션(`xvm-session`)은 매크로 토큰 span에 대상 스칼라 원문을 pending으로 넣는 `detach_macro`를 더한다. 저장할 때 원본이 매크로인 편집을 푸는 편집으로 넘긴다.
- 앱(`xvm-app`)은 매크로 행에 [고정값으로]를 두고, 여러 줄 행에 [편집]과 여러 줄 입력 창을 둔다.

**Tech Stack:** Rust 2024, gpui `=0.3.0`, gpui-component(`longbridge/gpui-kit` `c21e755`, 여러 줄 입력은 `InputState::multi_line`), thiserror

**Spec:** `docs/superpowers/specs/2026-12-13-xvm-manager-v1-3-design.md`

## Global Constraints

- AGENTS.md의 모든 규칙을 따른다.
  - 실제 폴더 `C:\Games\World_of_Tanks_ASIA\res_mods\configs\xvm`는 읽지도 쓰지도 않는다. `%APPDATA%\XvmManager`에도 접근하지 않는다.
  - `py_macro/`의 `.py`는 다루지 않는다.
  - 테스트 밖에서 `unwrap`/`expect`를 쓰지 않는다.
  - 오류는 계층별 `thiserror`로 둔다.
  - 사용자 문구는 `crates/xvm-app/locales/{ko,en,ja,ru,zh-CN}/ui.toml` 5개 언어에 두고, 다섯 파일의 키 집합을 같게 유지한다.
  - TDD로 작업한다.
- 확인 명령 3개가 모두 통과해야 한다.
  - `cargo test --workspace`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo fmt --all -- --check`
- 의존 방향 `xvm-app → xvm-session → xvm-store → xc-core`는 그대로다. GPUI는 `xvm-app`에만 둔다.
- 코어 크레이트(`xc-core`, `xvm-store`)는 덧붙이기만 한다. 기존 공개 타입과 함수의 시그니처와 동작을 바꾸지 않는다. `Edit` 구조체에 필드를 더하지 않는다.
- 쓰기는 `xvm-store::save_file`만 한다. 저장 전 백업, 지문 충돌 감지, 원자 교체는 그대로다.
- `.xc` 바이트(BOM, 줄바꿈)를 보존한다. 편집한 토큰 밖의 바이트는 하나도 바뀌면 안 된다.
- 앱을 띄워 확인할 때는 디버그 빌드와 `XVM_MANAGER_HOME=target/xvm-home-<task>`만 쓴다. `--real`과 릴리스 빌드는 쓰지 않는다.
- 커밋 메시지는 Conventional Commits 형식이다. 접두사는 영어로, 설명과 본문은 한국어로 쓴다. 바꾼 파일만 경로로 지정해 스테이징한다.
- Task가 끝나면 이 계획서의 해당 체크박스를 같은 커밋에서 체크한다.

## Review Focus

1. **풀고, 고치고, 두 번 되돌리기**
   - 기대: 첫 되돌리기는 값 편집을, 두 번째는 풀기를 되돌린다. 행은 다시 매크로 행이 되고 pending은 0이다.
   - 테스트: Task 2의 `detach_edit_then_undo_twice_restores_macro`
2. **대상에 저장 전 편집이 있을 때 풀기**
   - 기대: 화면에 보이는 편집된 대상 원문이 복사된다(설계 9.1).
   - 테스트: Task 2의 `detach_copies_pending_target_text`
3. **같은 줄에 주석이 있는 매크로를 풀어 저장**
   - 예: `"en": ${"def.en"}, // c`
   - 기대: 매크로 토큰만 바뀌고 쉼표, 공백, 주석, 줄바꿈 바이트는 그대로다.
   - 테스트: Task 2의 `detach_save_changes_only_macro_token`
4. **표시 없는 매크로↔값 변경**
   - 기대: `verify`와 `verify_with_detached`(표시 목록에 없는 경로) 모두 거절한다.
   - 테스트: Task 1의 `unflagged_macro_to_scalar_rejected`, `scalar_to_macro_rejected_even_if_flagged`
5. **입력 창이 `\r\n`을 주는 경우와 `\r`이 든 원래 값**
   - 기대: `\r\n`은 파일에 `\n` 이스케이프로 들어간다. `\r`이 든 원래 값은 [편집] 없이 읽기 전용으로 남는다.
   - 테스트: Task 4의 `multiline_confirm_normalizes_crlf`, `value_with_cr_stays_read_only`

## 파일 구조

| 파일 | 책임 | Task |
|---|---|---|
| `crates/xc-core/src/verify.rs` | `verify_with_detached` 추가. `verify`는 빈 목록으로 위임한다 | 1 |
| `crates/xc-core/src/lib.rs` | 새 함수 재수출 | 1 |
| `crates/xvm-session/src/session.rs` | `detach_macro`, `is_detached`, 푼 경로의 `set_value` | 2 |
| `crates/xvm-session/src/save.rs` | 원본이 매크로인 편집을 `verify_with_detached`로 넘긴다 | 2 |
| `crates/xvm-session/tests/detaching.rs` | 세션 풀기 테스트(새 파일) | 2 |
| `crates/xvm-app/src/tree_model.rs` | `RowKind::Macro.detachable`, `RowKind::Editable.detached_from` | 3 |
| `crates/xvm-app/src/app_state.rs` | `detach_macro_at`, 여러 줄 대화상자 상태와 확정 | 3, 4 |
| `crates/xvm-app/src/views/tree_view.rs` | [고정값으로] 버튼, 원래 참조 표시 | 3 |
| `crates/xvm-app/src/views/editors.rs` | 여러 줄 행의 [편집] 버튼 | 4 |
| `crates/xvm-app/src/views/dialogs.rs` | 여러 줄 입력 창 | 4 |
| `crates/xvm-app/src/views/mod.rs` | 오류 화면 본문을 그릴 때 만들기 | 5 |
| `crates/xvm-session/src/save.rs`, `restore.rs` | 복원 전용 실패 이유 | 5 |
| `crates/xvm-app/src/messages.rs`, `locales/*/ui.toml` | 새 문구 | 3, 4, 5 |
| `crates/xvm-app/locales/choices.toml` | `justify` 근거 확인 결과 | 5 |
| `docs/manual-checklist.md`, `README.md` | v1.3 절과 사용 안내 | 6 |

**순서와 동시 실행**
- Task 1 → 2 → 3은 차례로 한다. 앞 Task의 인터페이스를 쓰기 때문이다.
- Task 4는 Task 1, 2와 동시에 해도 된다. 이 둘은 `ui.toml`을 고치지 않는다.
- Task 3, 4, 5는 모두 `ui.toml`과 `messages.rs`를 고치므로 동시에 하지 않는다.

---

### Task 1: 코어 — 매크로를 값으로 푸는 편집의 검사

**Files:**
- Modify: `crates/xc-core/src/verify.rs`
- Modify: `crates/xc-core/src/lib.rs`(재수출)
- Test: `crates/xc-core/src/verify.rs`의 `#[cfg(test)]` 모듈(기존 테스트와 같은 곳)

**Interfaces:**
- Produces:
  - `pub fn verify_with_detached(original: &Document, edits: &[Edit], detached: &[NodePath], new_src: &str) -> Result<Document, VerifyError>`
  - `pub fn verify(...)`는 시그니처와 동작이 그대로다. 본문은 `verify_with_detached(original, edits, &[], new_src)`다.
- 규칙(설계 6.2):
  - `detached`에 든 경로의 편집은 원본 노드가 `Value::Macro`여야 한다(같은 path와 span).
  - 새 노드는 같은 경로의 `Value::Scalar`이고, 원문이 `new_text`와 정확히 같아야 한다.
  - 그 경로는 `kind` 비교에서 매크로(3)→스칼라(2)를 허용한다.
  - `detached`에 없는 편집의 규칙은 지금과 같다. 원본이 스칼라이고, 같은 스칼라 종류여야 한다.
  - `detached`에 있는데 편집이 없는 경로, 또는 원본이 매크로가 아닌 경로는 `EditTargetMismatch(path)`다.

- [x] **Step 1: 실패하는 테스트를 쓴다**

```rust
// src: "{\n  \"def\": { \"en\": \"0xF50800\" },\n  \"a\": ${\"def.en\"}, // c\n  \"b\": 1\n}\n"
#[test] fn detached_macro_to_scalar_accepted()
// a의 매크로 span을 "\"0x123456\""로 바꾸고 detached=[a] → Ok. 새 문서에서 a는 Scalar.
#[test] fn unflagged_macro_to_scalar_rejected()
// 같은 편집을 verify(...)로, 그리고 verify_with_detached(..., &[], ...)로 → 둘 다 Err(EditTargetMismatch(a))
//   (원본 노드가 스칼라가 아니므로 편집 대상 검증에서 거절)
#[test] fn scalar_to_macro_rejected_even_if_flagged()
// b("1")를 "${\"def.en\"}"로 바꾸고 detached=[b] → Err(EditTargetMismatch(b))
#[test] fn detached_flag_without_edit_rejected()
// edits 없이 detached=[a] → Err(EditTargetMismatch(a))
#[test] fn detached_edit_must_keep_outside_bytes()
// a를 풀면서 주석 "// c"를 지우는 new_src → Err(OutsideBytesChanged{..})
#[test] fn detached_and_normal_edit_together()
// a 풀기 + b를 "2"로 → Ok. 다른 값(def.en)은 그대로.
```

- [x] **Step 2:** `cargo test -p xc-core verify` → 새 테스트가 컴파일 오류나 FAIL이다.
- [x] **Step 3:** `verify_with_detached`를 구현하고, `verify`를 위임으로 바꾼다. `lib.rs`의 `pub use verify::{…}`에 더한다.
- [x] **Step 4:** `cargo test -p xc-core` → 모두 PASS(기존 테스트 포함). clippy, fmt도 통과한다.
- [x] **Step 5: 커밋** `feat(xc-core): 매크로를 값으로 푸는 편집 검사`

### Task 2: 세션 — 매크로 풀기

**Files:**
- Modify: `crates/xvm-session/src/session.rs`
- Modify: `crates/xvm-session/src/save.rs`(`save_one`)
- Create: `crates/xvm-session/tests/detaching.rs`(기존 `tests/editing.rs`의 `open()` 방식과 `common` 모듈을 쓴다)

**Interfaces:**
- Consumes: `xc_core::verify_with_detached`(Task 1)
- Produces:
  - `pub fn detach_macro(&mut self, file: &str, path: &NodePath) -> Result<(), SessionError>`
    - 노드가 `Value::Macro`가 아니면 `NotEditable`이다. 이미 풀린 경로(pending 있음)도 `NotEditable`이다.
    - `self.workspace().resolve(&loc)`로 최종 대상을 찾는다. 해석 실패나 대상이 스칼라(`Value::Scalar`, `Null` 제외)가 아니면 `NotEditable`이다.
    - pending에 넣는 원문: 대상 위치의 `pending_text`가 있으면 그것, 없으면 대상 문서의 `doc.text(node.span)`(설계 9.1)
    - `Change { before: None, after: Some(text) }`를 undo에 쌓고 redo를 비운다.
  - `pub fn is_detached(&self, file: &str, path: &NodePath) -> bool`: 원본 노드가 매크로이고 pending이 있으면 true
  - `set_value`: 원본이 매크로이고 `is_detached`이면 허용한다. 인코딩 기준 원문은 원본 매크로 원문이 아니라 현재 pending 원문이다. 이 경로에서는 결과가 원본과 같아질 수 없으므로 `after`는 항상 `Some`이다.
  - `save_one`: 편집 가운데 원본 노드가 `Value::Macro`인 경로를 모아 `verify_with_detached`에 넘긴다.
- `classify`가 매크로를 `NotEditable`로 거절하는 기존 규칙은 풀리지 않은 경로에서 그대로다(`macro_and_container_not_editable` 테스트 유지).

- [x] **Step 1: 실패하는 테스트를 쓴다**(fixture: 공식 `default`. 대상 예: `markersAliveNormal.xc`에서 `${"def.…"}`가 쓰인 색 경로 하나. 구현자가 고르고, 테스트 상단 상수로 둔다)

```rust
#[test] fn detach_puts_target_token_as_pending()
// detach 후 pending_text(file, path) == 대상 토큰 원문(따옴표 포함), pending_count()==1, is_detached==true, 디스크 불변
#[test] fn detach_rejects_container_and_null_targets()
// @xvm.xc의 "hangar"(${"hangar.xc":"hangar"}) → Err(NotEditable)
#[test] fn detach_twice_rejected()
#[test] fn detach_follows_macro_chain()
// 임시 사본에 a→${"b"}, b→${"c"}, c:"x" 를 가진 파일을 만들어 a를 풀면 "\"x\""
#[test] fn detach_copies_pending_target_text()
// 대상 경로를 set_value로 먼저 바꾼 뒤 풀면 그 pending 원문이 복사된다
#[test] fn detached_path_accepts_set_value_and_keeps_quote_style()
// 풀고 NewValue::Color("123456") → pending == 대상과 같은 따옴표·접두사 형식의 "0x123456"
#[test] fn detach_edit_then_undo_twice_restores_macro()
// detach → set_value → undo → pending==대상 원문 → undo → pending_count()==0, is_detached==false; redo 두 번이면 다시 편집값
#[test] fn detach_save_changes_only_macro_token()
// 풀고 저장 → 새 파일 바이트 == 원본 바이트에서 매크로 토큰 구간만 대상 원문으로 바꾼 것, 백업 1건, 다시 로드 후 노드는 Scalar
```

- [x] **Step 2:** `cargo test -p xvm-session --test detaching` → FAIL
- [x] **Step 3:** 위 Interfaces대로 구현한다.
- [x] **Step 4:** `cargo test --workspace` PASS, clippy와 fmt 통과
- [x] **Step 5: 커밋** `feat(xvm-session): 매크로를 고정값으로 풀기`

### Task 3: 앱 — [고정값으로]

**Files:**
- Modify: `crates/xvm-app/src/tree_model.rs`, `src/app_state.rs`, `src/views/tree_view.rs`, `src/messages.rs`(필요하면), `locales/*/ui.toml`
- Test: `crates/xvm-app/tests/app_state.rs`, `tree_model` 테스트가 있는 곳

**Interfaces:**
- Consumes: `Session::detach_macro`, `Session::is_detached`(Task 2)
- Produces:
  - `RowKind::Macro`에 `detachable: bool` 추가. 해석에 성공하고 최종 대상이 `Null`이 아닌 스칼라이며, 상속 행이 아니면 true다.
  - 풀린 경로의 행은 `RowKind::Editable { ty, text, dirty: true, detached_from: Some(<원래 매크로 원문>) }`이다. `ty`는 최종 대상 노드의 `classify` 결과다. 일반 Editable은 `detached_from: None`이다.
  - `pub fn detach_macro_at(&mut self, file: &str, path: &NodePath)`(AppState): gate를 거친다(대화상자 열림, 조합 중이면 거절). 성공하면 `after_change`와 같은 갱신을 한다.
  - ui 키(5개 언어): `button_detach_macro`(ko "고정값으로"), `detached_from`(ko "원래: {macro}")
- 풀린 행의 편집기는 `ty`에 따른 기존 편집기(색상, 입력, 드롭다운, 불리언)를 그대로 쓴다. 드롭다운 규칙은 그 행의 경로로 찾는다.

- [x] **Step 1: 실패하는 테스트**

```rust
#[test] fn macro_row_detachable_only_for_scalar_targets()
// 색 매크로 행 detachable==true, @xvm.xc "hangar" 행 false, 해석 실패 매크로 false
#[test] fn detach_turns_row_into_editable_with_origin()
// detach_macro_at 후 같은 행이 Editable{ty: Color, dirty: true, detached_from: Some("${\"def.…\"}")}
#[test] fn detach_refused_while_dialog_open_or_composing()
#[test] fn undo_after_detach_returns_macro_row()
```

- [x] **Step 2:** FAIL 확인
- [x] **Step 3:** 구현한다. 행에는 [원본으로 이동] 옆에 [고정값으로]를 둔다. 풀린 행의 라벨 아래 설명 자리에 `detached_from`을 흐린 글자로 보인다. 행 높이(`ROW_HEIGHT`)는 바꾸지 않는다.
- [x] **Step 4:** 확인 명령 3개가 통과한다. 화면 확인: `XVM_MANAGER_HOME=target/xvm-home-v13-t3`에서 풀기 전과 후를 `target/v13-task-3-{before,after}.png`로 남기고(라이트 1, 다크 1), 앱을 종료한다.
- [x] **Step 5: 커밋** `feat(xvm-app): 매크로를 고정값으로 바꾸기`

### Task 4: 앱 — 여러 줄 문자열 편집

**Files:**
- Modify: `crates/xvm-app/src/app_state.rs`, `src/views/editors.rs`, `src/views/dialogs.rs`, `src/views/mod.rs`(대화상자 연결), `src/row_text.rs`, `locales/*/ui.toml`
- Test: `crates/xvm-app/tests/app_state.rs`, `tests/row_text.rs`

**Interfaces:**
- Produces:
  - `Dialog::MultiLine { file: String, path: NodePath }`
  - `pub fn open_multiline(&mut self, file: &str, path: &NodePath, snapshot: EditorSnapshot)`: gate를 거친다. 대상이 설계 6.1의 대상 행이 아니면 아무것도 하지 않는다.
  - `pub fn confirm_multiline(&mut self, text: &str)`: `\r\n`과 `\r`을 `\n`으로 바꾼 뒤 `set_value(NewValue::Text)`로 기록하고 대화상자를 닫는다. 같은 값이면 기록하지 않는다.
  - `pub fn cancel_multiline(&mut self)`: 아무것도 기록하지 않고 닫는다.
  - `pub fn multiline_editable(display: &str) -> bool`(`row_text.rs`): `\n`이나 `\t`가 있고 `\r`이 없으면 true
  - ui 키(5개 언어): `button_edit_multiline`(ko "편집"), `multiline_title`(ko "{key} 편집"), `multiline_cr_readonly`(ko "읽기 전용 — \r이 든 값"). 기존 `multiline_readonly`를 더 쓰지 않으면 5개 언어에서 지운다.
- 창: 여러 줄 입력(`InputState::new(window, cx).multi_line()`)이고, 스크롤된다. Enter는 줄바꿈, [확인]과 [취소], Esc는 취소다. 크기와 단축키는 구현자가 정한다.

- [x] **Step 1: 실패하는 테스트**

```rust
#[test] fn multiline_editable_rules()
// "a\nb"→true, "a\tb"→true, "a\r\nb"→false, "ab"→false
#[test] fn multiline_confirm_records_one_change()
// markersAliveNormal.xc의 여러 줄 값에 open → confirm("{{dmg}}\n{{l10n:blownUp}}") → pending_count()==1, pending 원문에 "\\n" 포함·날것 개행 없음
#[test] fn multiline_confirm_normalizes_crlf()
// confirm("x\r\ny") → pending 원문 "\"x\\ny\""
#[test] fn multiline_cancel_records_nothing()
#[test] fn multiline_same_value_records_nothing()
#[test] fn value_with_cr_stays_read_only()
// 임시 사본에 "\"a\\rb\"" 값을 둔 행은 open_multiline 후에도 dialog==None
#[test] fn multiline_open_refused_while_composing()
```

- [x] **Step 2:** FAIL 확인
- [x] **Step 3:** 구현한다. 여러 줄 행은 첫 줄(`multiline_first_line`, pending 반영) 옆에 [편집]을 둔다.
- [x] **Step 4:** 확인 명령 3개가 통과한다. 화면 확인: `XVM_MANAGER_HOME=target/xvm-home-v13-t4`에서 창이 열린 화면을 `target/v13-task-4-{light,dark}.png`로 남기고, 한글을 조합하며 입력해 본 뒤 앱을 종료한다.
- [x] **Step 5: 커밋** `feat(xvm-app): 여러 줄 문자열 편집`

### Task 5: 미룬 결함 5건

**Files:**
- Modify: `crates/xvm-session/src/save.rs`(`SaveFailReason`), `src/restore.rs`, `crates/xvm-app/src/app_state.rs`, `src/views/editors.rs`, `src/views/mod.rs`, `src/main.rs`, `src/messages.rs`, `locales/*/ui.toml`, `locales/choices.toml`
- Test: `crates/xvm-session/tests/restoring.rs`, `crates/xvm-app/tests/app_state.rs`, `messages.rs` 테스트

**Interfaces:**
- Produces:
  - `SaveFailReason::NotRestorable { rel: String }`: 복원에서 고를 수 없는 pick의 이유다. `message`는 "복원할 수 없는 파일입니다({rel}). 원본 파일은 변경되지 않았습니다"다. 앱 문구 키는 `save_fail_not_restorable`이고 5개 언어에 둔다.
  - `pub enum OpenError { Env(EnvError), Session(SessionError) }`이고, `AppState.open_error: Option<OpenError>`다. `pub fn open_error_message(&self) -> Option<String>`이 지금 언어로 만든다. 오류 화면은 그릴 때마다 이 함수를 부른다.
  - 드롭다운 보류 선택: 보류 값이 있으면 렌더가 표시를 보류 값으로 둔다. `commit_before_dialog`가 드롭다운 보류 선택도 확정한다.
  - `justify`: XVM 주석이나 공식 문서에서 `align`의 `justify` 근거를 찾는다. 있으면 `[keys] align`에 넣고 근거 주석을 단다. 없으면 바꾸지 않는다. 어느 쪽이든 찾은 곳을 계획서 결과 절에 적는다.

- [x] **Step 1: 실패하는 테스트**

```rust
#[test] fn unselectable_pick_reports_not_restorable()          // restoring.rs: reason==NotRestorable{rel}, original_untouched
#[test] fn error_screen_message_follows_language()             // app_state: open_error 상태에서 언어 변경 → open_error_message가 새 언어
#[test] fn blocked_choice_shows_deferred_value()               // app_state 수준에서 보류 선택이 표시값으로 쓰인다
#[test] fn commit_before_dialog_commits_deferred_choice()
#[test] fn choosing_same_or_unknown_value_keeps_bytes()        // 샌드박스 사본: 같은 값/목록 밖 값 재선택 → 저장 → 파일 바이트 동일(pending 0이라 저장할 것이 없으면 디스크 바이트 비교로 확인)
```

- [x] **Step 2:** FAIL 확인
- [x] **Step 3:** 구현한다.
- [x] **Step 4:** 확인 명령 3개가 통과한다.
- [x] **Step 5: 커밋** `fix: v1.2에서 미룬 결함 반영`

**결과**
- `justify` 근거: 찾지 못해 `choices.toml`을 바꾸지 않았다.
  - `tests/fixtures/xvm`의 `.xc` 전체에 `justify`가 없다. `align` 주석은 `(left, center, right)`만 적는다(예: `default/markersAliveNormal.xc:94`, `markersAliveExtended.xc:67`).
  - 웹 검색(`XVM modxvm textFormat align justify`)에서도 XVM 공식 문서의 근거는 나오지 않았다.
- 계획과 달라진 점
  - `EnvError`는 복제할 수 없다. 그래서 `OpenError`에 담으려고 `AppState::failed`가 `&EnvError` 대신 `EnvError`를 받는다.
  - 드롭다운 보류 선택은 `AppState`가 보관한다(`commit_choice_at`, `choice_display`, `has_deferred_choices`, `commit_deferred_choices`). 뷰의 `ChoiceEditor.deferred`는 없앴다.
  - 복원의 `invalid` 경우(고를 수 없음, 지문·현재 바이트 없음, `.xc`가 아님, 같은 내용, 전환 대상 프로필을 열 수 없음)는 모두 `NotRestorable`로 알린다.

### Task 6: 수동 체크리스트와 문서

**Files:**
- Modify: `docs/manual-checklist.md`, `README.md`, 이 계획서

- [x] **Step 1:** `docs/manual-checklist.md` 끝에 "## v1.3" 절을 더한다. 첫머리에 샌드박스 안내를 두고, 항목마다 `- [ ]`를 쓴다. 적어도 다음을 넣는다.
  - 색 매크로 행에서 [고정값으로] → 같은 색이 보이고 변경 1건
  - 푼 행의 색을 바꾸고 저장 → 공유 원본과 다른 매크로 행은 그대로
  - 풀고 고친 뒤 되돌리기 두 번 → 매크로 행으로 돌아감
  - 섹션을 가리키는 매크로(`@xvm.xc`의 `hangar`)에는 [고정값으로]가 없음
  - 여러 줄 값 [편집] → 창에서 줄을 바꿔 고치고 [확인] → 첫 줄 표시가 바뀜
  - 여러 줄 창에서 Esc, [취소] → 변경 0건
  - 여러 줄 창에서 한글 조합 입력이 깨지지 않음
  - 저장한 여러 줄 값을 메모장으로 열면 `\n`으로 들어 있음
  - 오류 화면에서 언어를 바꾸면 본문도 바뀜
  - 영어, 일본어, 러시아어, 중국어 화면에서 새 버튼과 창 문구가 잘리지 않음
- [x] **Step 2:** README에 [고정값으로]와 여러 줄 [편집] 사용 방법을 기존 문체로 더한다.
- [x] **Step 3: 사람 확인.** 사용자가 v1.3 절을 수행하고 결과를 표시한다.
- [x] **Step 4: 커밋** `docs: v1.3 수동 체크리스트와 사용 안내`

## 진행 결과와 v1.4 후보

**사용자 확인 결과**

- 2026-12-13 사용자가 수동 체크리스트 v1.3 절 15개 항목을 모두 통과로 확인했다.
- 최종 리뷰 판정은 "수정 후 머지"였다. 지적한 사항은 `6acf065`에서 고쳤다.
- 테스트 414개가 통과했다. clippy 경고와 fmt 차이는 없다.
- 실행 중에 생긴 일
  - Codex 워커가 새 hook 확인 화면에서 멈췄다. 그래서 Task 5, Task 6, 마지막 수정은 Claude 워커가 맡았다(사용자 결정).
  - Task 4 워커가 처음 앱을 띄울 때 설정 파일 없이 실행했다. 앱은 샌드박스를 만들려고 실제 폴더를 복사(읽기)했다. 쓰기는 없었고, 복사본은 지웠다(사용자 결정). 그 뒤에는 지시서에 "config.toml을 먼저 쓰고 확인한 뒤 실행한다"를 넣었다.
  - 작업 중 실제 폴더의 `windfury/playersPanel.xc` 저장 4건은 사용자가 실제 모드 앱으로 직접 한 것이다.

**v1.4 후보(v1.3에서 미룬 것)**
- 테스트 공백
  - 다른 파일을 대상으로 하는 매크로 풀기
  - BOM이 있는 파일에서 풀고 저장하기
  - 저장 직후 `can_undo`/`can_redo`
  - 대상의 편집을 되돌린 뒤에도 푼 값이 유지되는지
- 중간 매크로가 풀린 체인에서, 저장 전 미리보기 값과 저장 후 값이 다르다.
- `detach_macro_at`에 조합 관문이 없다. `pub(crate)`로 줄이거나 주석으로 밝힌다.
- 푼 행의 사용처 수 테스트, `request_detach_macro`와 대화상자 조합 테스트가 없다.
- 상속 행 미리보기가 따옴표와 `\n`을 원문 그대로 보인다.
- 복원에서 전환 대상 프로필을 열 수 없는 경우도 `NotRestorable`로 뭉뚱그려진다.
- 원래 v1.4 범위: 상속(`$ref`) 키 덮어쓰기.
