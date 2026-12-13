# XVM Manager v1.9 구현 계획: 배열 요소 복제와 삭제

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 배열 요소 행에서 요소를 복제하거나 지우는 편집을 보류하고, 저장 전에도 바뀐 모양으로 보여 준다.

**Architecture:** xc-core가 요소 삭제·복제 편집과 그 검증을 제공한다(삭제 규칙은 `member_removal`과 공유). 세션은 배열당 하나의 구조 변경을 보류하고 미리보기·저장·diff에 넣는다. 앱은 버튼, 보류 배열 읽기 전용 표시, 문구를 더한다.

**Tech Stack:** Rust 2024, GPUI, 기존 워크스페이스

**Spec:** `docs/superpowers/specs/2026-12-14-xvm-manager-v1-9-design.md`

## Global Constraints

- 실제 XVM 폴더 `C:\Games\World_of_Tanks_ASIA\res_mods\configs\xvm`와 `%APPDATA%\XvmManager`는 건드리지 않는다. `--real`과 release 빌드는 쓰지 않는다.
- 의존 방향은 `xvm-app → xvm-session → xvm-store → xc-core`이고, GPUI는 `xvm-app`에만 둔다.
- 테스트 밖에서는 `unwrap`/`expect`를 쓰지 않는다. 사용자에게 보이는 문구는 5개 언어 `ui.toml`에 설계 3절 문구 그대로 쓴다.
- `.xc` fixture는 바이트 그대로 둔다. 새 입력이 필요하면 테스트 안에서 임시 폴더에 쓴다.
- TDD로 작업한다. `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`가 모두 통과해야 한다.
- 커밋은 Conventional Commits 형식이고, 설명과 본문은 한국어로 쓴다.

## Review Focus

1. 바뀐 범위 밖 바이트 보존(BOM+CRLF). → `element_edits_keep_other_bytes_crlf_bom`
2. 마지막 요소 복제·삭제의 쉼표, 같은 줄 뒤 주석 보존. → `duplicate_last_element_adds_comma_keeps_comment`, `remove_last_element_drops_previous_comma`
3. 유일 요소 삭제 → 빈 배열이 파싱된다. → `remove_only_element_leaves_empty_array`
4. 매크로가 가리키는 요소 뒤를 바꾸려 하면 거절. → `element_edit_rejected_when_later_item_referenced`
5. 구조 변경 보류 중 배열 안 값 편집 거절, undo 뒤 다시 가능. → `array_pending_blocks_inner_edits_until_undo`

---

### Task 1: 구현

**Files:**
- Modify: `crates/xc-core/src/remove.rs`(공통 삭제 규칙, `element_removal`), 새 함수 `element_duplicate`(같은 파일이나 `insert.rs`), `crates/xc-core/src/verify.rs`, `crates/xc-core/src/lib.rs`
- Modify: `crates/xvm-session/src/session.rs`, `crates/xvm-session/src/save.rs`
- Modify: `crates/xvm-app/src/tree_model.rs`, `crates/xvm-app/src/app_state.rs`, `crates/xvm-app/src/views/tree_view.rs`, `crates/xvm-app/src/messages.rs`
- Modify: `crates/xvm-app/locales/{ko,en,ja,ru,zh-CN}/ui.toml`
- Test: `crates/xc-core/tests/`(새 `array_elements.rs`), `crates/xvm-session/tests/`(새 `array_elements.rs`), `crates/xvm-app/tests/tree_model.rs`, `crates/xvm-app/tests/app_state.rs`

**Interfaces:**
- Produces: `xc_core::element_removal(doc: &Document, array: &NodePath, index: usize) -> Option<Edit>`, `xc_core::element_duplicate(doc: &Document, array: &NodePath, index: usize) -> Option<Edit>`.
- Produces: `Session::remove_element(&mut self, file: &str, array: &NodePath, index: usize) -> Result<(), SessionError>`, `Session::duplicate_element(...)`(같은 모양), `Session::array_pending(&self, file: &str, array: &NodePath) -> bool`.
- Produces: `AppState::request_remove_element(...)`, `AppState::request_duplicate_element(...)`(기존 `request_revert_override`와 같은 모양).

- [ ] **Step 1: xc-core 실패 테스트**(`crates/xc-core/tests/array_elements.rs`)
  - `duplicate_middle_element_own_line`: `"{\n  \"a\": [\n    1, // one\n    2\n  ]\n}"`에서 `a[0]` 복제 → `"{\n  \"a\": [\n    1, // one\n    1,\n    2\n  ]\n}"`.
  - `duplicate_last_element_adds_comma_keeps_comment`: `"{\n  \"a\": [\n    1,\n    2 // two\n  ]\n}"`에서 `a[1]` 복제 → `"{\n  \"a\": [\n    1,\n    2, // two\n    2\n  ]\n}"`.
  - `duplicate_inline`: `"{\"a\": [1, 2, 3]}"`에서 `a[1]` → `"{\"a\": [1, 2, 2, 3]}"`.
  - `duplicate_object_element`: 여러 줄 객체 요소를 복제하면 원문 그대로 이어 붙고 파싱된다.
  - `remove_middle_element_own_line`, `remove_last_element_drops_previous_comma`, `remove_inline`(`[1, 2, 3]`에서 `[1]` → `[1, 3]`).
  - `remove_only_element_leaves_empty_array`: `"{\"a\": [\n  1\n]}"` → 파싱되고 `a`가 빈 배열.
  - `element_edits_keep_other_bytes_crlf_bom`: BOM+CRLF 원문에서 복제와 삭제 각각, 바뀐 범위 밖 바이트가 같다. 복제한 새 줄은 CRLF.
  - `verify_allows_element_edits`: 위 편집만 통과하고 다른 요소를 바꾸는 편집은 거절.
- [ ] **Step 2: 세션 실패 테스트**(`crates/xvm-session/tests/array_elements.rs`, 임시 프로필)
  - `duplicate_element_previews_and_saves`: 미리보기 배열 길이가 1 늘고 저장 바이트가 기대 원문과 같다. `diff_preview`에 `old_text == ""` 항목.
  - `remove_element_previews_and_saves`: 같은 방식, `new_text == ""`.
  - `element_edit_undo_redo`.
  - `array_pending_blocks_inner_edits_until_undo`: 보류 중 `set_value(배열 안)`이 `NotEditable`, undo 뒤 성공.
  - `element_edit_rejected_with_pending_inner_edit`, `element_edit_rejected_twice_same_array`.
  - `element_edit_rejected_when_later_item_referenced`: 다른 키의 매크로가 `a`의 2번 요소(이 코드베이스의 배열 경로 매크로 표기)를 가리킬 때 `a[1]` 삭제·복제는 거절, 가리키는 요소보다 뒤만 바꾸면 허용.
- [ ] **Step 3: 앱 실패 테스트**
  - `element_rows_have_duplicate_and_remove`(tree_model): 배열 요소 행에만 버튼 표시 플래그.
  - `pending_array_rows_are_read_only_preview`: 복제 보류 뒤 그 배열 행 수가 1 늘고 요소 행이 편집 불가, 머리 행 둘째 줄이 `array_pending`.
  - `element_edit_failure_shows_message`(app_state): 거절 시 토스트에 `element_edit_failed` 문구와 원본 미변경 안내.
- [ ] **Step 4: 실패 확인** `cargo test --workspace` → 위 테스트들이 실패한다.
- [ ] **Step 5: 구현**(설계 3절)
- [ ] **Step 6: 확인 명령 3개 통과**
- [ ] **Step 7: 커밋** `feat: 배열 요소 복제와 삭제`(Task 1 체크박스 포함)

### Task 2: 수동 확인과 기록

- [ ] **Step 1:** `docs/manual-checklist.md`에 `## v1.9` 절을 쓴다(샌드박스 `target\xvm-fixture-v19`, `target\xvm-home-v19`).
- [ ] **Step 2:** Claude가 샌드박스 앱을 화면 조작해 확인하고, 결과를 이 계획의 "진행 결과"에 적는다.

## 진행 결과

(실행 후 채운다)
