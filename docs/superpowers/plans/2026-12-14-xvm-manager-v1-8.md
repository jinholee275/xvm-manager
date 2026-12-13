# XVM Manager v1.8 구현 계획: 덮어쓴 키를 상속으로 되돌리기, v1.7 한계 2건

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 저장된 덮어쓴 키를 지워 다시 물려받게 하는 [상속으로 되돌리기]를 더하고, 저장 전 덮어쓴 행의 출처와 상속 행 순서를 저장 뒤와 맞춘다.

**Architecture:** xc-core가 멤버 삭제 편집(`member_removal`)과 삭제를 허용하는 검증을 제공한다. 세션은 `ChangeTarget::Remove`로 보류하고 미리보기와 저장에 함께 적용한다. 앱은 버튼, 되돌린 행 문구, 변경 내역 표시를 더하고 상속 목록을 미리보기 `ref_provided`로 구한다.

**Tech Stack:** Rust 2024, GPUI, 기존 워크스페이스

**Spec:** `docs/superpowers/specs/2026-12-14-xvm-manager-v1-8-design.md`

## Global Constraints

- 실제 XVM 폴더 `C:\Games\World_of_Tanks_ASIA\res_mods\configs\xvm`와 `%APPDATA%\XvmManager`는 건드리지 않는다. `--real`과 release 빌드는 쓰지 않는다.
- 의존 방향은 `xvm-app → xvm-session → xvm-store → xc-core`이고, GPUI는 `xvm-app`에만 둔다.
- 테스트 밖에서는 `unwrap`/`expect`를 쓰지 않는다. 사용자에게 보이는 문구는 5개 언어 `ui.toml`에 설계 3절의 문구 그대로 쓴다.
- `.xc` fixture는 바이트 그대로 둔다. 새 입력이 필요하면 테스트 안에서 임시 폴더에 쓴다.
- TDD로 작업한다. `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`가 모두 통과해야 한다.
- 커밋은 Conventional Commits 형식이고, 설명과 본문은 한국어로 쓴다.

## Review Focus

1. 지운 뒤 바이트: 지운 범위 밖은 한 바이트도 바뀌지 않는다(CRLF, BOM 포함). → `removal_keeps_other_bytes_crlf_bom`
2. 마지막 멤버를 지울 때 앞 쉼표 처리(같은 줄 주석이 붙은 쉼표 포함). → `removal_last_member_drops_previous_comma`, `removal_last_member_keeps_comment_after_comma`
3. 되돌리기 후 undo/redo, 그리고 되돌린 키에 다시 [덮어쓰기]를 시도. → `revert_override_undo_redo`, `revert_then_override_rejected`
4. 되돌릴 멤버 안에 보류 편집이 있으면 거절. → `revert_rejects_pending_edit_inside`
5. 되돌린 행이 트리에서 상속 행으로 하나만 보이고(중복 없음), 저장 뒤에도 같은 자리. → `reverted_row_shows_inherited_once`

---

### Task 1: 구현

**Files:**
- Create or Modify: 새 `crates/xc-core/src/remove.rs`(또는 `insert.rs`)의 `member_removal`, `crates/xc-core/src/verify.rs`(삭제 허용), `crates/xc-core/src/lib.rs`(내보내기)
- Modify: `crates/xvm-session/src/session.rs`(`ChangeTarget::Remove`, `revert_override`, `is_reverted`, `can_revert_override`, 미리보기, `diff_preview`), `crates/xvm-session/src/save.rs`(삭제 편집 적용과 검증)
- Modify: `crates/xvm-app/src/tree_model.rs`(버튼 조건, 되돌린 행, `inherited_sources`), `crates/xvm-app/src/app_state.rs`(`request_revert_override`), `crates/xvm-app/src/views/tree_view.rs`(버튼), 변경 내역 대화상자 뷰
- Modify: `crates/xvm-app/locales/{ko,en,ja,ru,zh-CN}/ui.toml`(`button_revert_override`, `reverted_pending`, `revert_failed`, `diff_removed`)
- Test: xc-core 단위 테스트, `crates/xvm-session/tests/overriding.rs`, `crates/xvm-app/tests/tree_model.rs`, `crates/xvm-app/tests/app_state.rs`

**Interfaces:**
- Produces: `xc_core::member_removal(doc: &Document, object: &NodePath, key: &str) -> Option<Edit>`(`Edit.new_text`는 빈 문자열, `Edit.path`는 지울 멤버 경로).
- Produces: `Session::revert_override(&mut self, file: &str, object: &NodePath, key: &str) -> Result<(), SessionError>`, `Session::is_reverted(&self, file: &str, path: &NodePath) -> bool`, `Session::can_revert_override(&self, file: &str, path: &NodePath) -> bool`.
- Produces: `AppState::request_revert_override(...)`(기존 `request_override_inherited`와 같은 모양).

- [x] **Step 1: xc-core 실패 테스트**
  - `removal_middle_member_own_line`: `"{\n  \"$ref\": {\"path\":\"a\"},\n  \"k\": 1, // c\n  \"b\": 2\n}"`에서 `k`를 지우면 `"{\n  \"$ref\": {\"path\":\"a\"},\n  \"b\": 2\n}"`.
  - `removal_last_member_drops_previous_comma`: `"{\n  \"$ref\": {\"path\":\"a\"},\n  \"k\": 1\n}"` → `"{\n  \"$ref\": {\"path\":\"a\"}\n}"`.
  - `removal_last_member_keeps_comment_after_comma`: `"{\n  \"$ref\": {\"path\":\"a\"}, // r\n  \"k\": 1\n}"` → `"{\n  \"$ref\": {\"path\":\"a\"} // r\n}"`.
  - `removal_same_line_members`: `"{ \"$ref\": {\"path\":\"a\"}, \"k\": 1, \"b\": 2 }"` → `"{ \"$ref\": {\"path\":\"a\"}, \"b\": 2 }"`, 그리고 `"{ \"$ref\": {\"path\":\"a\"}, \"k\": 1 }"` → `"{ \"$ref\": {\"path\":\"a\"} }"`.
  - `removal_multiline_value`: 값이 여러 줄 객체인 멤버를 지우면 그 줄들만 사라진다.
  - `removal_keeps_other_bytes_crlf_bom`: BOM+CRLF 원문에서 지운 범위 밖 바이트가 같고 결과가 파싱된다.
  - `removal_rejects_ref_member`: `$ref` 키는 `None`.
  - `verify_allows_member_removal`: 삭제 편집을 허용한 검증이 통과하고, 다른 노드를 바꾸는 편집은 거절한다.
- [x] **Step 2: 세션 실패 테스트**(`overriding.rs`, 임시 프로필, 예: `{"base":{"k":1,"j":2},"child":{"$ref":{"path":"base"},"k":5}}`)
  - `revert_override_previews_inherited`: `revert_override(child, k)` 뒤 미리보기에서 `child.k`가 `base.k`로 해석되고 값 `1`, 원본에는 그대로 `5`. `is_reverted`가 참.
  - `revert_override_undo_redo`.
  - `revert_then_override_rejected`: 되돌림이 보류된 키에 `override_inherited`는 `NotEditable`(취소는 undo로만 한다).
  - `revert_rejects_pending_edit_inside`, `revert_rejects_non_overridden_key`(`$ref`가 제공하지 않는 로컬 키).
  - `revert_override_saves_removal`: 저장한 파일 바이트가 기대 원문과 같고 백업이 생긴다. `diff_preview`에 `old_text == "5"`, `new_text == ""` 항목.
- [x] **Step 3: 앱 실패 테스트**
  - `revert_button_only_on_overridden_local_key`(tree_model): 덮어쓴 로컬 키 행에만 되돌리기 가능 표시(행 필드 이름은 구현자가 정한다).
  - `reverted_row_shows_inherited_once`: 되돌린 뒤 그 경로 행이 하나, 상속 행, 값 `1`, 둘째 줄 문구가 `reverted_pending`.
  - `overridden_row_source_uses_preview_chain`: y → x → w, x에 저장 전 덮어쓰기와 값 변경을 둔 뒤 y를 덮어쓰면 y 행의 출처가 `x.value`.
  - `inherited_order_matches_after_save`: 같은 상태에서 y의 상속 행 순서가 저장 뒤 순서와 같다.
  - `diff_dialog_shows_removed`(app_state): 변경 내역 문자열에 `(삭제)`.
- [x] **Step 4: 실패 확인** `cargo test --workspace` → 위 테스트들이 실패한다.
- [x] **Step 5: 구현**(설계 3절)
- [x] **Step 6: 확인 명령 3개 통과**
- [x] **Step 7: 커밋** `feat: 덮어쓴 키를 상속으로 되돌리기`(Task 1 체크박스 포함)

### Task 2: 수동 확인과 기록

- [ ] **Step 1:** `docs/manual-checklist.md`에 `## v1.8` 절을 쓴다(샌드박스 `target\xvm-fixture-v18`, `target\xvm-home-v18`). v1.7 알려진 한계 2건에 "(v1.8에서 고침)"을 붙인다.
- [ ] **Step 2:** Claude가 샌드박스 앱을 화면 조작해 확인하고, 결과를 이 계획의 "진행 결과"에 적는다.

## 진행 결과

(실행 후 채운다)
