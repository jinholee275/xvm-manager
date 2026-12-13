# XVM Manager v2.0 구현 계획: 일반 키 추가와 삭제

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 카탈로그에 있는 빠진 키를 기본 프로필 값으로 추가하고, 덮어쓰지 않은 로컬 키를 지우는 편집을 보류·미리보기·저장한다.

**Architecture:** xc-core가 객체 끝 추가 편집(`member_append`)과 검증을 제공하고 삭제는 v1.8 `member_removal`을 쓴다. 세션은 기본 프로필을 읽기 전용으로 불러와 값 원문을 얻고, 추가·삭제를 보류해 미리보기·저장·diff에 넣는다. 앱은 [키 추가] 선택 대화상자, [키 삭제], 보류 행 표시를 더한다.

**Tech Stack:** Rust 2024, GPUI, 기존 워크스페이스

**Spec:** `docs/superpowers/specs/2026-12-14-xvm-manager-v2-0-design.md`

## Global Constraints

- 실제 XVM 폴더 `C:\Games\World_of_Tanks_ASIA\res_mods\configs\xvm`와 `%APPDATA%\XvmManager`는 건드리지 않는다. `--real`과 release 빌드는 쓰지 않는다. 기본 프로필 폴더는 읽기만 한다.
- 의존 방향은 `xvm-app → xvm-session → xvm-store → xc-core`이고, GPUI는 `xvm-app`에만 둔다. 카탈로그(`xvm.toml`)는 앱에 있으므로 후보 키 목록은 앱이 세션에 넘긴다.
- 테스트 밖에서는 `unwrap`/`expect`를 쓰지 않는다. 사용자에게 보이는 문구는 5개 언어 `ui.toml`에 설계 3절 문구 그대로 쓴다.
- `.xc` fixture는 바이트 그대로 둔다. 새 입력이 필요하면 테스트 안에서 임시 폴더에 쓴다.
- TDD로 작업한다. `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`가 모두 통과해야 한다.
- 커밋은 Conventional Commits 형식이고, 설명과 본문은 한국어로 쓴다.

## Review Focus

1. 마지막 멤버 뒤 같은 줄 주석이 있을 때 쉼표 위치와 주석 보존(BOM+CRLF). → `append_after_last_member_with_comment_crlf_bom`
2. 여러 줄 객체 값의 들여쓰기 옮기기. → `append_multiline_value_reindented`
3. 빈 객체와 한 줄 객체. → `append_to_empty_object`, `append_inline_object`
4. 매크로가 가리키는 키 삭제 거절. → `remove_key_rejected_when_referenced`
5. 기본 프로필 값에 매크로가 있으면 후보에서 빠진다. → `addable_keys_skip_macro_values`

---

### Task 1: 구현

**Files:**
- Modify: `crates/xc-core/src/insert.rs`(`member_append`, `reindent`), `crates/xc-core/src/verify.rs`, `crates/xc-core/src/lib.rs`
- Modify: `crates/xvm-store/src/`(기본 프로필 파일 읽기 전용 로드가 필요하면)
- Modify: `crates/xvm-session/src/session.rs`, `crates/xvm-session/src/save.rs`
- Modify: `crates/xvm-app/src/describe.rs`(객체 경로의 자식 카탈로그 키 목록), `crates/xvm-app/src/tree_model.rs`, `crates/xvm-app/src/app_state.rs`, `crates/xvm-app/src/views/tree_view.rs`(+ 선택 대화상자 뷰), `crates/xvm-app/src/messages.rs`
- Modify: `crates/xvm-app/locales/{ko,en,ja,ru,zh-CN}/ui.toml`
- Test: `crates/xc-core/tests/member_append.rs`(새), `crates/xvm-session/tests/keys.rs`(새), `crates/xvm-app/tests/`(기존 tree_model/app_state 테스트 파일)

**Interfaces:**
- Produces: `xc_core::member_append(doc: &Document, object: &NodePath, key: &str, value_text: &str) -> Option<Edit>`(줄바꿈은 문서에서 판단), `xc_core::reindent(text: &str, from: &str, to: &str) -> String`.
- Produces: `Session::addable_keys(&self, file: &str, object: &NodePath, candidates: &[String]) -> Vec<String>`, `Session::add_key(&mut self, file: &str, object: &NodePath, key: &str) -> Result<(), SessionError>`, `Session::remove_key(&mut self, file: &str, object: &NodePath, key: &str) -> Result<(), SessionError>`, `Session::is_added(&self, file: &str, path: &NodePath) -> bool`, `Session::is_removed(&self, file: &str, path: &NodePath) -> bool`.
- Produces: `Descriptions::child_keys(&self, file: &str, object: &NodePath) -> Vec<String>`(카탈로그에서 경로가 object + 키 하나인 항목).
- Produces: `AppState::request_add_key(...)`, `AppState::request_remove_key(...)`.

- [x] **Step 1: xc-core 실패 테스트**(`crates/xc-core/tests/member_append.rs`)
  - `append_own_line`: `"{\n  \"a\": 1\n}"`에 `b`=`2` → `"{\n  \"a\": 1,\n  \"b\": 2\n}"`.
  - `append_after_last_member_with_comment_crlf_bom`: `"\u{feff}{\r\n  \"a\": 1 // c\r\n}"`에 `b`=`2` → `"\u{feff}{\r\n  \"a\": 1, // c\r\n  \"b\": 2\r\n}"`.
  - `append_after_trailing_comma`: `"{\n  \"a\": 1,\n}"` → `"{\n  \"a\": 1,\n  \"b\": 2\n}"`(쉼표를 더 넣지 않는다).
  - `append_inline_object`: `"{\"o\": {\"a\": 1}}"`의 `o`에 `b`=`2` → `"{\"o\": {\"a\": 1, \"b\": 2}}"`.
  - `append_to_empty_object`: `"{\"o\": {}}"`의 `o`에 `b`=`2` → `"{\"o\": { \"b\": 2 }}"`.
  - `append_multiline_value_reindented`: `reindent("{\n    \"x\": 1\n  }", "  ", "      ")` → `"{\n        \"x\": 1\n      }"`, 이를 넣은 결과가 파싱되고 `b.x == 1`.
  - `verify_allows_member_append`: 위 편집만 통과하고 다른 멤버를 바꾸는 편집은 거절.
- [x] **Step 2: 세션 실패 테스트**(`crates/xvm-session/tests/keys.rs`, 임시 루트에 `default/`와 `mine/` 프로필)
  - `addable_keys_lists_missing_catalog_keys`: 후보 `["a","b","c"]`, `mine` 객체에 `a`만 있고 default에 `a,b,c` → `["b","c"]`. 상속으로 있는 키는 빠진다.
  - `addable_keys_skip_macro_values`: default의 `c` 값이 `${"x"}`면 빠진다.
  - `addable_keys_empty_on_default_profile`.
  - `add_key_previews_and_saves`: 미리보기에 키가 있고 저장 바이트가 기대 원문과 같다(default 원문 값 복사). `diff_preview`에 `old_text == ""`. 기본 프로필 파일 바이트는 그대로.
  - `add_two_keys_keeps_order`.
  - `remove_key_previews_and_saves`, `key_edit_undo_redo`.
  - `remove_key_rejected_when_referenced`, `remove_key_rejected_for_overridden_and_ref`, `add_and_remove_same_object_rejected`.
- [x] **Step 3: 앱 실패 테스트**
  - `child_keys_from_catalog`(describe): 정확한 경로만, 패턴 제외.
  - `object_row_has_add_key_only_when_addable`, `local_row_has_remove_key`(덮어쓴 행과 `$ref` 행에는 없음).
  - `added_and_removed_rows_show_pending_text`: 둘째 줄 `added_pending` / `removed_pending`, 읽기 전용.
  - `key_edit_failure_shows_message`: 토스트에 `key_edit_failed` 문구와 원본 미변경 안내.
- [x] **Step 4: 실패 확인** `cargo test --workspace` → 위 테스트들이 실패한다.
- [x] **Step 5: 구현**(설계 3절)
- [x] **Step 6: 확인 명령 3개 통과**
- [x] **Step 7: 커밋** `feat: 일반 키 추가와 삭제`(Task 1 체크박스 포함)

### Task 2: 수동 확인과 기록

- [x] **Step 1:** `docs/manual-checklist.md`에 `## v2.0` 절을 쓴다(샌드박스 `target\xvm-fixture-v20`, `target\xvm-home-v20`, 복사본에 `default`를 복사한 확인용 프로필).
- [x] **Step 2:** Claude가 샌드박스 앱을 화면 조작해 확인하고, 결과를 이 계획의 "진행 결과"에 적는다.

## 진행 결과

- Task 1: Codex 워커가 구현했다(`041f39f`). 테스트 585개, clippy, fmt 통과. 기본 프로필은 파일별로 xvm-store를 통해 필요할 때 읽어 세션에 캐시하고, 행 플래그는 `key_addable`, `key_removable`, `key_pending`, 키 선택은 키 이름 버튼과 설명을 나열하는 스크롤 모달이다.
- Task 2: 샌드박스(`target\xvm-fixture-v20`, `target\xvm-home-v20`, 복사본에 `default`를 복사한 `mine` 프로필에서 `battle.showPostmortemTips` 제거)에서 네 항목을 모두 확인했다.
  - [키 추가] → 후보는 `showPostmortemTips` 한 개(설명 포함). 고르면 끝에 `added_pending` 행, [키 추가] 사라짐.
  - 저장 → `"minimapDeadSwitch": true,` + CRLF 새 줄 `    "showPostmortemTips": true`. `default/battle.xc`는 그대로.
  - `clanIconsFolder` [키 삭제] → `removed_pending` 행, 저장하면 그 줄만 사라짐(위 주석은 남음).
- 최종 리뷰(ecc:rust-reviewer): Critical 없음, Important 2건(복사 값의 default 줄바꿈 유입, `@xvm.xc`가 가리키는 섹션 삭제 허용)과 Minor(기본 프로필 캐시 갱신 안 됨)는 Claude가 고쳤다(`fix:` 커밋, 테스트 3개 추가, 588개 통과). 나머지 Minor와 화면에서 본 개수 표시는 체크리스트 v2.0 알려진 한계로 남겼다.
