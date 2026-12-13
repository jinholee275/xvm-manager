# XVM Manager v1.4 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 값 하나를 물려받는 상속(`$ref`) 행을 그 객체 안에 직접 쓴 키로 덮어써 편집할 수 있게 한다. v1.3에서 미룬 것도 처리한다.

**Architecture:**
- 코어(`xc-core`)에 `$ref` 뒤 삽입 지점 계산, 삽입 텍스트 만들기, "표시한 키 삽입"을 허용하는 검사 `verify_with`를 덧붙인다.
- 세션(`xvm-session`)은 기존 pending(치환) 맵과 별도로 삽입 보류 맵을 두고, `override_inherited`, 되돌리기, 저장 연결을 더한다.
- 앱(`xvm-app`)은 상속 행에 [덮어쓰기]를 두고, 덮어쓴 행을 저장 전까지 그 자리에서 편집 행으로 보인다.

**Tech Stack:** Rust 2024, gpui `=0.3.0`, gpui-component(`longbridge/gpui-kit` `c21e755`), thiserror

**Spec:** `docs/superpowers/specs/2026-12-13-xvm-manager-v1-4-design.md`(특히 6절과 9절)

## Global Constraints

- AGENTS.md의 모든 규칙을 따른다.
  - 실제 폴더 `C:\Games\World_of_Tanks_ASIA\res_mods\configs\xvm`는 읽지도 쓰지도 않는다. `%APPDATA%\XvmManager`에도 접근하지 않는다.
  - `py_macro/`의 `.py`는 다루지 않는다.
  - 테스트 밖에서 `unwrap`/`expect`를 쓰지 않는다. 오류는 계층별 `thiserror`로 둔다.
  - 사용자 문구는 `crates/xvm-app/locales/{ko,en,ja,ru,zh-CN}/ui.toml` 5개 언어에 두고, 다섯 파일의 키 집합을 같게 유지한다.
  - TDD로 작업한다.
- 확인 명령 3개가 모두 통과해야 한다: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`
- 의존 방향 `xvm-app → xvm-session → xvm-store → xc-core`는 그대로다. GPUI는 `xvm-app`에만 둔다.
- 코어 크레이트(`xc-core`, `xvm-store`)는 덧붙이기만 한다. 기존 공개 타입과 함수(`verify`, `verify_with_detached`, `apply_edits`, `Edit`)의 시그니처와 동작을 바꾸지 않는다. `Edit` 구조체에 필드를 더하지 않는다. 삽입은 빈 span(`start == end`)의 `Edit`으로 나타낸다.
- 쓰기는 `xvm-store::save_file`만 한다. 저장 전 백업, 지문 충돌 감지, 원자 교체는 그대로다.
- `.xc` 바이트(BOM, 줄바꿈)를 보존한다. 삽입 텍스트 밖의 바이트는 하나도 바뀌면 안 된다. 삽입하는 줄바꿈은 그 파일이 쓰는 것(`\r\n` 또는 `\n`)을 따른다.
- 앱을 띄워 확인할 때는 디버그 빌드만 쓴다. 먼저 `target/xvm-home-<task>/config.toml`에 root = 워크트리의 `tests/fixtures/xvm` 사본 경로를 쓰고 그 내용을 출력해 확인한 뒤 `XVM_MANAGER_HOME=target/xvm-home-<task>`로 띄운다. `--real`과 릴리스 빌드는 쓰지 않는다.
- 커밋 메시지는 Conventional Commits 형식이다. 접두사는 영어로, 설명과 본문은 한국어로 쓴다. 바꾼 파일만 경로로 지정해 스테이징한다.
- Task가 끝나면 이 계획서의 해당 체크박스를 같은 커밋에서 체크한다.

## Review Focus

1. **`$ref`가 마지막 멤버인 여러 줄 객체(쉼표 없음)에 덮어쓰기 저장**
   - 기대: `"$ref": {…},\n<들여쓰기>"key": 값` 이 되어 다시 파싱된다. 닫는 `}` 줄은 그대로다.
   - 테스트: Task 1의 `insert_after_last_ref_member_adds_comma`
2. **CRLF 파일(default 프로필)에서 덮어쓰기 저장**
   - 기대: 삽입된 줄바꿈이 `\r\n`이다. LF 파일에서는 `\n`이다. 그 밖의 바이트는 그대로다.
   - 테스트: Task 1의 `insert_text_uses_file_line_ending`, Task 2의 `override_save_on_crlf_fixture_preserves_bytes`
3. **같은 객체에 두 키를 덮어쓰고 되돌리기·다시 하기 후 저장**
   - 기대: 되돌리기·다시 하기가 덮어쓰기 단위로 동작하고, 두 키가 생성 순서대로 CRLF 줄에 들어간다.
   - 테스트: Task 2의 `two_overrides_undo_redo_roundtrip_saves_combined_crlf` (되돌리기는 LIFO이므로 위 roundtrip 테스트로 대신한다)
4. **표시하지 않은 키 추가, 다른 위치 삽입, 매크로/객체 값 삽입**
   - 기대: `verify_with`가 모두 거절한다.
   - 테스트: Task 1의 `unflagged_insert_rejected`, `insert_not_after_ref_rejected`, `inserted_non_scalar_rejected`
5. **원본에 저장 전 편집이 있는 상속 키 덮어쓰기**
   - 기대: 화면에 보이는(보류된) 원본 원문이 복사된다. 덮어쓴 행의 값이 그 순간 원래 상속 행 미리보기와 같다.
   - 테스트: Task 2의 `override_copies_pending_source_text`

## 파일 구조

| 파일 | 책임 | Task |
|---|---|---|
| `crates/xc-core/src/insert.rs`(새 파일) | `$ref` 뒤 삽입 지점과 삽입 텍스트 | 1 |
| `crates/xc-core/src/verify.rs` | `VerifyAllow`, `verify_with` 추가 | 1 |
| `crates/xc-core/src/lib.rs` | 새 항목 재수출 | 1 |
| `crates/xvm-session/src/session.rs` | 삽입 보류 맵, `override_inherited`, `is_overridden`, 되돌리기, pending 조회 확장 | 2 |
| `crates/xvm-session/src/save.rs` | 삽입을 빈 span `Edit`으로 만들어 `verify_with`로 검사, 차이 보기 | 2 |
| `crates/xvm-app/src/tree_model.rs` | 덮어쓸 수 있는 상속 행 표시, 덮어쓴 행을 편집 행으로 | 3 |
| `crates/xvm-app/src/app_state.rs`, 행 렌더링 파일 | [덮어쓰기] 버튼, 관문, 오류 토스트 | 3 |
| `crates/xvm-app/locales/*/ui.toml` | 새 문구 5개 언어 | 3, 4 |
| `crates/xvm-session/src/restore.rs`, `save.rs` | `ProfileUnavailable` | 4 |
| `docs/manual-checklist.md`(기존 체크리스트 파일), `README.md` | v1.4 절과 사용 안내 | 5 |

---

### Task 1: 코어 — 삽입 지점과 `verify_with`

**Files:**
- Create: `crates/xc-core/src/insert.rs`
- Modify: `crates/xc-core/src/verify.rs`, `crates/xc-core/src/lib.rs`
- Test: 같은 파일의 `#[cfg(test)]` 모듈

**Interfaces:**
- Produces:
  - `pub struct InsertPoint { pub offset: usize, pub sep: String }` — `offset`은 `$ref` 멤버 값의 닫는 `}` 바로 뒤 바이트 위치. `sep`은 `"\r\n"`/`"\n"` + `"$ref"` 줄 맨 앞 공백, 또는 `" "`(설계 9절 4).
  - `pub fn ref_insert_point(doc: &Document, object: &NodePath) -> Option<InsertPoint>` — 객체에 `"$ref"` 멤버가 정확히 하나이고 값이 객체일 때만 `Some`.
  - `pub fn insertion_text(point: &InsertPoint, entries: &[(&str, &str)]) -> String` — `(키, 값 원문)`을 순서대로 `,<sep>"키": 값`으로 이어 붙인다. 키는 JSON 문자열로 이스케이프한다.
  - `pub struct VerifyAllow<'a> { pub detached: &'a [NodePath], pub inserted: &'a [NodePath] }`
  - `pub fn verify_with(original: &Document, edits: &[Edit], allow: &VerifyAllow, new_src: &str) -> Result<Document, VerifyError>` — `verify_with_detached`는 `inserted`가 빈 목록인 `verify_with`와 같은 결과여야 한다(`verify_with_detached`를 이것에 위임해도 된다).
  - 삽입 표시 경로 `object + key`의 편집은 빈 span이고 `span.start == ref_insert_point(original, object)?.offset`이어야 한다. 한 객체에 여러 키를 넣을 때는 그 객체의 삽입 표시 경로들이 모두 하나의 빈 span `Edit`(경로는 그중 첫 키)으로 들어온다. 이 규칙을 문서 주석에 적는다.

- [x] **Step 1: 실패하는 테스트 작성** — 파일 원문은 각 테스트 안의 짧은 문자열로 둔다.
  - `insert_point_multiline_with_following_member`: `"x": {\n    "$ref": { "path":"def.a" },\n    "b": 1\n  }` → `sep == "\n    "`, `offset`은 `$ref` 값 `}` 바로 뒤
  - `insert_after_last_ref_member_adds_comma`: `$ref`가 마지막 멤버 → `apply_edits` 결과에 `"$ref": { "path":"def.a" },\n    "alpha": 50\n  }`가 들어 있고 다시 파싱된다
  - `insert_point_single_line_object`: `{ "$ref": { "path":"def.a" }, "from": 99 }` → `sep == " "`
  - `insert_text_uses_file_line_ending`: CRLF 원문이면 `sep`이 `"\r\n"`으로 시작한다
  - `insert_point_none_without_single_object_ref`: `$ref` 없음, `$ref` 두 개, `"$ref": "s"` → 모두 `None`
  - `insertion_text_two_keys_in_order`: `entries = [("a","1"),("b","\"t\"")]` → `",\n    \"a\": 1,\n    \"b\": \"t\""`
  - `verify_with_accepts_flagged_insert`: 삽입 하나 + 같은 파일 다른 곳의 일반 스칼라 편집 하나 → `Ok`
  - `verify_with_accepts_inserts_in_two_objects`
  - `unflagged_insert_rejected`: 같은 편집을 `inserted` 없이 → `Err`
  - `insert_not_after_ref_rejected`: 빈 span이 다른 위치 → `Err(EditTargetMismatch(_))`
  - `inserted_non_scalar_rejected`: 삽입 값이 `{}` 또는 `${"def.a"}` → `Err`
  - `inserted_key_already_present_rejected`: 객체에 이미 있는 키 → `Err`
  - `verify_with_detached_unchanged`: 기존 `verify_with_detached` 테스트들이 그대로 통과한다(수정하지 않는다)
- [x] **Step 2: 실패 확인** — `cargo test -p xc-core insert` / `verify_with` → 컴파일 실패 또는 FAIL
- [x] **Step 3: 구현** — `insert.rs`와 `verify_with`. 노드 비교는 인덱스 짝짓기 대신 새 노드 목록에서 삽입 경로(와 그 하위 없음)를 건너뛰며 맞춘다(설계 9절 3). 바깥 바이트 검사는 기존 `check_outside_bytes`를 그대로 쓴다.
- [x] **Step 4: 통과 확인** — `cargo test -p xc-core` PASS, clippy·fmt 통과
- [x] **Step 5: 커밋** — `feat(xc-core): $ref 뒤 키 삽입과 verify_with`

### Task 2: 세션 — 덮어쓰기 보류, 되돌리기, 저장

**Files:**
- Modify: `crates/xvm-session/src/session.rs`, `crates/xvm-session/src/save.rs`, `crates/xvm-session/src/error.rs`(필요하면)
- Test: 같은 파일 테스트 모듈과 기존 세션 통합 테스트 위치

**Interfaces:**
- Consumes: Task 1의 `ref_insert_point`, `insertion_text`, `VerifyAllow`, `verify_with`
- Produces:
  - `pub fn override_inherited(&mut self, file: &str, object: &NodePath, key: &str) -> Result<(), SessionError>` — `workspace().inherited(&Location{file, object})`로 `key`의 원본을 찾고, 원본 값이 문자열·숫자·불리언일 때 원문(보류가 있으면 보류 원문)을 복사한다. 오류는 `SessionError::NotEditable(Location{file, object+key})`. 실패 조건: 파일 파싱 실패, `ref_insert_point`가 `None`, 키가 이미 직접 있음, 이미 덮어씀, 원본이 편집 가능한 스칼라가 아님.
  - `pub fn is_overridden(&self, file: &str, path: &NodePath) -> bool` — `path = object + key`의 삽입 보류가 있으면 true
  - `set_value(file, object+key, new)` — 삽입 보류 경로이면 보류 원문을 `encode_value(보류 원문, &new)`로 바꾼다. 결과가 원본 복사값과 같아도 삽입은 남긴다(삽입은 되돌리기로만 없앤다).
  - `pending_text(file, object+key)` — 삽입 보류의 값 원문을 돌려준다.
  - `pending_count`는 삽입 하나를 1로 센다. `dirty_files`에 그 파일이 들어간다.
  - `diff_preview`의 `ValueChange`는 삽입이면 `old_text = ""`, `new_text = 값 원문`, `path = object + key`
- 내부 표현(설계자 결정): `pending`과 별도로 `pub(crate) inserts: BTreeMap<(String, NodePath), PendingInsert>`; `PendingInsert { object: NodePath, key: String, text: String, seq: u64 }`. `Change`는 치환과 삽입을 구분하는 enum으로 바꾸거나 삽입용 필드를 더한다(구현자 선택). 덮어쓰기 생성 = 한 단계, 이후 값 편집 = 별도 단계.
- 저장(`save_one`): 객체별로 남은 삽입을 `seq` 순으로 모아 `insertion_text`로 빈 span `Edit` 하나를 만든다. 일반·풀기 편집과 함께 `verify_with`에 넘긴다.

- [x] **Step 1: 실패하는 테스트 작성** — fixture는 `tests/fixtures/xvm/default`의 임시 사본(기존 세션 테스트 방식)을 쓴다. 대상 예: `battleLabelsTemplates.xc`의 `def.hitLogBackground`가 물려받는 스칼라 키 하나(구현자가 실제 키를 고른다).
  - `override_creates_editable_pending_with_source_text`: 덮어쓴 뒤 `pending_text`가 원본 토큰 원문, `pending_count() == 1`, `is_overridden == true`
  - `override_copies_pending_source_text`: 원본을 먼저 `set_value`로 고친 뒤 덮어쓰면 보류 원문이 복사된다
  - `override_rejects_object_source_and_existing_key`: 원본이 객체인 키, 이미 직접 있는 키(예: `enabled`) → `Err(NotEditable)`
  - `override_then_edit_then_undo_twice`: 첫 되돌리기는 값 편집, 둘째는 덮어쓰기를 취소한다. 다시 하기 두 번으로 복원
  - `two_overrides_undo_both_then_reapply_second_saves_second_only`
  - `two_overrides_undo_redo_roundtrip_saves_combined_crlf`
  - `override_save_on_crlf_fixture_preserves_bytes`: 저장한 파일 = 원본 바이트 + 삽입 텍스트 하나(정확한 위치), 삽입 줄바꿈은 `\r\n`, 다시 열면 그 키가 직접 키이고 `inherited`에서 빠진다
  - `override_save_on_lf_and_bom_file`: 임시 파일을 LF·BOM으로 만들어 같은 검사
  - `override_and_detach_and_edit_same_file_save_once`
  - `diff_preview_lists_override_with_empty_old_text`
- [x] **Step 2: 실패 확인** — `cargo test -p xvm-session override` FAIL
- [x] **Step 3: 구현**
- [x] **Step 4: 통과 확인** — `cargo test --workspace` PASS, clippy·fmt 통과
- [x] **Step 5: 커밋** — `feat(xvm-session): 상속 키 덮어쓰기 보류와 저장`

### Task 3: 앱 — [덮어쓰기] 버튼과 덮어쓴 행

**Files:**
- Modify: `crates/xvm-app/src/tree_model.rs`, `crates/xvm-app/src/app_state.rs`, 행을 그리는 파일(현재 `RowKind::Inherited`와 `Macro.detachable` 버튼을 그리는 곳), `crates/xvm-app/locales/*/ui.toml`

**Interfaces:**
- Consumes: Task 2의 `override_inherited`, `is_overridden`, `pending_text`, `set_value`
- Produces:
  - `RowKind::Inherited`에 `overridable: bool` 필드 추가 — 원본 노드가 `Value::Scalar`이고, `$ref` 객체가 행이 보이는 파일에 직접 있으며(매크로로 펼친 객체가 아님), `ref_insert_point`가 `Some`일 때 true
  - 덮어쓴(보류) 키는 상속 행 자리에서 `RowKind::Editable { ty, text, dirty: true, detached_from: None, overridden: true }`로 나온다. `Editable`에 `overridden: bool` 필드를 더한다. 원래 상속 행 순서 그대로 둔다(설계 9절 7).
  - `pub(crate) fn override_inherited_at(&mut self, file: &str, object: &NodePath, key: &str)` — 대화상자가 열려 있으면 무시, 실패하면 토스트
  - `pub fn request_override_inherited(&mut self, file: &str, object: &NodePath, key: &str, snapshot: EditorSnapshot)` — `request_detach_macro`와 같은 조합 관문
  - ui 키(5개 언어): `button_override_inherited`("덮어쓰기"), `overridden_pending`("덮어씀(저장 전)"), `override_failed`(원본 파일은 변경되지 않았다는 문구 포함)

- [x] **Step 1: 실패하는 테스트 작성**
  - `inherited_scalar_row_is_overridable` / `inherited_object_row_not_overridable` / `inherited_row_in_macro_expanded_object_not_overridable`
  - `overridden_row_becomes_editable_in_place`: 덮어쓴 뒤 같은 인덱스에 `Editable{overridden: true}`, 값이 직전 상속 행 미리보기와 같은 원문
  - `undo_override_restores_inherited_row`
  - `request_override_blocked_while_composing`
  - `override_with_dialog_open_is_ignored`
  - `override_ui_keys_exist_in_all_languages`(기존 키 집합 일치 테스트가 있으면 그것이 잡는다)
- [x] **Step 2: 실패 확인** — `cargo test -p xvm-app override` FAIL
- [x] **Step 3: 구현** — 버튼은 `Macro` 행의 [고정값으로] 버튼과 같은 모양·자리. 덮어쓴 행 표시는 v1.3 "원래: …" 표시와 어울리게 둔다.
- [x] **Step 4: 통과 확인** — 확인 명령 3개 통과. Global Constraints대로 디버그 앱을 띄워 `battleLabelsTemplates.xc`에서 덮어쓰기 → 편집 → 저장 → 다시 열기를 한 번 해 보고 결과를 보고서에 적는다.
- [x] **Step 5: 커밋** — `feat(xvm-app): 상속 행 덮어쓰기`

### Task 4: v1.3에서 미룬 것

**Files:**
- Modify: `crates/xvm-session/src/session.rs`(테스트), `crates/xvm-session/src/restore.rs`, `crates/xvm-session/src/save.rs`, `crates/xvm-app/src/tree_model.rs`, `crates/xvm-app/src/app_state.rs`, `crates/xvm-app/src/messages.rs`, `crates/xvm-app/locales/*/ui.toml`

**Interfaces:**
- Produces:
  - `SaveFailReason::ProfileUnavailable { profile: String }` — 복원에서 전환 대상 프로필을 열 수 없을 때. `original_untouched: true`. ui 키 `save_fail_profile_unavailable`(5개 언어, `{profile}` 자리표시자)
  - `detach_macro_at`은 `pub(crate)`로 줄이고, 관문이 없는 이유(호출자가 관문을 이미 거쳤다)를 주석으로 적는다.

- [x] **Step 1: 실패하는 테스트 작성**
  - 세션 테스트 공백: `detach_target_in_other_file`, `detach_save_on_bom_file_keeps_bom`, `undo_redo_false_right_after_save`, `detached_value_kept_after_target_edit_undone`
  - 체인 미리보기: `macro_preview_stops_at_detached_intermediate` — `a → ${b}`, `b → ${c}`에서 `b`를 풀고 고치면 `a` 행 미리보기 = `b`의 보류 원문(저장 뒤 값과 같다)
  - 앱 테스트: `detached_row_usage_count`, `request_detach_with_dialog_open_is_ignored`
  - 상속 미리보기: `inherited_preview_uses_display_rules` — 문자열 원본이 `"a\nb"`이면 미리보기는 따옴표 없이 일반 편집 행과 같은 표시 규칙(여러 줄은 첫 줄 + 표시)
  - 복원: `restore_reports_profile_unavailable` — 백업의 프로필 폴더가 없으면 `ProfileUnavailable`, 메시지에 프로필 이름과 untouched 문구(5개 언어)
- [x] **Step 2: 실패 확인** — 새 테스트가 FAIL(테스트 공백 4건은 처음부터 통과할 수 있다. 통과하면 그대로 둔다)
- [x] **Step 3: 구현**
- [x] **Step 4: 통과 확인** — 확인 명령 3개 통과
- [x] **Step 5: 커밋** — `fix: v1.3에서 미룬 것 처리`

### Task 5: 수동 체크리스트, README, 사람 확인

**Files:**
- Modify: 기존 수동 체크리스트 문서(v1.3 절이 있는 파일), `README.md`

- [x] **Step 1:** 체크리스트에 v1.4 절을 더한다. 항목: 덮어쓰기 버튼이 보이는 행/안 보이는 행, 덮어쓰기 직후 값, 편집·되돌리기 두 번, 두 키 덮어쓰기, 저장 뒤 파일 모양(여러 줄·마지막 멤버·한 줄 객체 각각), 차이 보기, 상속 미리보기 표시, 복원 오류 문구. 모든 항목은 샌드박스 모드에서 한다.
- [x] **Step 2:** README 사용 안내에 덮어쓰기 한 단락을 더한다.
- [x] **Step 3:** 사용자에게 체크리스트 확인을 요청한다(사용자가 결과를 알려 주면 체크한다). — 2026-12-14 사용자 요청으로 Claude가 샌드박스 앱을 화면 조작해 10개 항목을 모두 확인했다.
- [x] **Step 4: 커밋** — `docs: v1.4 수동 체크리스트와 사용 안내`

## 진행 결과

**확인 결과**
- 2026-12-14 사용자 요청으로 Claude가 샌드박스 모드 앱(`target/xvm-home-v14`, root = `target/xvm-fixture-v14`)을 화면 조작해 체크리스트 v1.4 절 10개 항목을 모두 통과로 확인했다. 저장 사례 3개는 바이트 비교로 확인했다. 삽입한 텍스트를 빼면 원본과 같았다.
  - 여러 줄: CRLF, 6칸 들여쓰기, 43바이트
  - `$ref`가 마지막 멤버: 15바이트
  - 한 줄 객체: 18바이트
- 실제 XVM 폴더는 열지도 고치지도 않았다.
- 최종 리뷰 판정은 "머지"였다. Minor 3건은 `eca3fe9`에서 반영했다. 테스트 476개가 통과했고 clippy 경고와 fmt 차이는 없다.
- 실행 중에 생긴 일
  - Codex 워커가 hook 확인 화면에서 멈추지 않았다. 워커를 매번 새로 띄우고, 이어 맡기기는 1차까지만 썼다.
  - 이 앱(GPUI)은 접근성 트리의 요소 위치가 실제 화면과 어긋난다. 그래서 화면 조작은 사용자 동의를 받고 창을 앞으로 가져와 좌표로 했다.

**확인 중 본 것(v1.5 후보)**
- 값 칸에 포커스가 있는 채로 Ctrl+Z를 누르면, 세션 값은 되돌아가지만 칸에는 포커스가 빠질 때까지 이전 글자가 남아 있다.
- 검색어가 걸려 있으면 상속 행이 보이지 않는다. 예: `damageText`로 걸러도 `ally.damageText` 아래 상속 키가 안 보인다. 상속 행은 검색 대상이 아니다.
- 배열 원소 안에 저장한 키는 설명 문구가 비어 있다. 예: `lines.vehicle[0].inmeters`. 도움말이 경로로만 찾기 때문으로 보인다.
- 이전 v1.4 후보 가운데 남은 것: "$ref" 줄 끝 주석 위치, 덮어쓴 행의 원본 정보 표시(알려진 한계 참고)
