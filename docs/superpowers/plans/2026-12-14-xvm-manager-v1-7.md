# XVM Manager v1.7 구현 계획: 덮어쓴 키를 저장 전에 반영, 검색 입력 지연, 같은 줄 `$ref` 들여쓰기

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 저장 전 덮어쓰기를 미리보기 분석에 넣고, 검색어를 늘릴 때 다시 검사하는 양을 줄이고, 같은 줄 `$ref`의 삽입 들여쓰기를 고친다.

**Architecture:** 세션의 미리보기 문서에 저장과 같은 삽입 편집을 적용한다. 트리는 덮어쓴 키만 원본 상속 목록으로 찾고 나머지는 미리보기로 구한다. 사이드바 캐시는 검색어가 좁아질 때 `false`를 재사용한다. 삽입 위치 규칙은 xc-core에서 고친다.

**Tech Stack:** Rust 2024, GPUI, 기존 워크스페이스

**Spec:** `docs/superpowers/specs/2026-12-14-xvm-manager-v1-7-design.md`

## Global Constraints

- 실제 XVM 폴더 `C:\Games\World_of_Tanks_ASIA\res_mods\configs\xvm`와 `%APPDATA%\XvmManager`는 건드리지 않는다. `--real`과 release 빌드는 쓰지 않는다.
- 의존 방향은 `xvm-app → xvm-session → xvm-store → xc-core`이고, GPUI는 `xvm-app`에만 둔다.
- 테스트 밖에서는 `unwrap`/`expect`를 쓰지 않는다. 사용자에게 보이는 문구는 5개 언어 `ui.toml`에 쓴다.
- `.xc` fixture는 바이트 그대로 둔다. 새 입력이 필요하면 테스트 안에서 임시 폴더에 쓴다.
- TDD로 작업한다. `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`가 모두 통과해야 한다.
- 커밋은 Conventional Commits 형식이고, 설명과 본문은 한국어로 쓴다.

## Review Focus

1. 덮어쓴 행이 미리보기에서 로컬 키가 되어도 트리에서 사라지거나 일반 행으로 바뀌지 않아야 한다. → `overridden_row_survives_preview_insert`
2. 덮어쓰기가 있는 세션을 저장한 바이트는 v1.6과 같아야 한다. → 기존 저장 테스트가 그대로 통과한다. 덮어쓰기와 매크로 풀기를 한 파일에 함께 두고 저장하는 `save_with_override_and_detach_unchanged`를 더한다.
3. 덮어쓰기를 되돌리면(undo) 미리보기도 원래대로 돌아가야 한다. → `preview_drops_override_after_undo`
4. 검색어를 지우거나(짧아지거나) 다른 글자로 바꾸면 재사용하지 않아야 한다. → `sidebar_cache_reuses_only_when_narrowing`
5. 같은 줄 `$ref`인데 다음 멤버도 같은 줄에 있으면 v1.5 동작이 그대로여야 한다. → `insert_point_same_line_ref_next_member_same_line`

---

### Task 1: 구현

**Files:**
- Modify: `crates/xc-core/src/insert.rs`(`ref_insert_point` 줄 끝 주석 분기)
- Modify: `crates/xvm-session/src/session.rs`(`build_preview`, `override_inherited`), `crates/xvm-session/src/save.rs`(삽입 편집 생성 함수 공유)
- Modify: `crates/xvm-app/src/tree_model.rs`(`inherited_rows`, 덮어쓴 행 `choices`·`usages`)
- Modify: `crates/xvm-app/src/app_state.rs`(`SidebarMatches` 재사용)
- Modify: `docs/superpowers/specs/2026-12-13-xvm-manager-v1-4-design.md` 9절의 y → x → w 문장(저장 전에도 x의 새 값을 복사한다로)
- Test: `crates/xc-core/src/insert.rs` 단위 테스트, `crates/xvm-session/tests/`(알맞은 기존 파일), `crates/xvm-app/tests/tree_model.rs`, `crates/xvm-app/src/app_state.rs`의 `#[cfg(test)]` 단위 테스트(캐시 내부 확인용)

**Interfaces:**
- Produces: `Session::preview_workspace()`/`preview_semantic()`이 덮어쓰기 삽입을 포함한다(시그니처 그대로). 덮어쓰기가 있으면 미리보기를 만든다(`Cow::Owned`).
- 삽입 편집은 저장과 같은 함수로 만든다. 예: `pub(crate) fn insert_edits(&self, file: &str) -> Option<Vec<Edit>>`를 `save.rs`나 `session.rs`에 두고 `append_insert_edits`와 `build_preview`가 함께 쓴다(이름은 구현자가 정해도 된다).

- [x] **Step 1: xc-core 실패 테스트**
  - `insert_point_same_line_ref_uses_next_member_indent`: CRLF 원문 `"{\r\n  \"x\": { \"$ref\": { \"path\": \"def.a\" }, // c\r\n    \"b\": 1\r\n  }\r\n}"`에서 `x`의 `sep == "\r\n    "`, `after_line_comment == true`. 삽입 뒤 파싱되고 `x.k`가 있다.
  - `insert_point_same_line_ref_next_member_same_line`: 다음 멤버가 `$ref`와 같은 줄에 있어 줄 끝 주석 분기에 들어가지 않는 원문에서 v1.6과 같은 `sep`.
- [x] **Step 2: 세션 실패 테스트**(필요하면 임시 폴더에 작은 프로필을 쓴다)
  - `preview_includes_pending_override`: `override_inherited` 뒤 `preview_workspace()`에서 그 경로가 해석되고, `set_value`로 바꾼 값이 미리보기 원문에 보인다. `workspace()`(원본)에는 없다.
  - `preview_drops_override_after_undo`.
  - `reinherited_value_follows_pending_override`: y → x → w에서 x를 덮어쓰고 값을 바꾸면 미리보기에서 y의 해당 키가 x의 새 값으로 해석된다.
  - `override_chain_copies_pending_parent`: 그 상태에서 y를 덮어쓰면 x의 새 값을 복사한다.
  - `detach_macro_copies_pending_override`: 덮어쓴 키를 가리키는 매크로를 [고정값으로] 풀면 덮어쓴 새 값이 복사된다.
  - `save_with_override_and_detach_unchanged`: 같은 파일에 덮어쓰기와 매크로 풀기를 함께 두고 저장한 바이트가 기대 원문과 같다.
- [x] **Step 3: 앱 실패 테스트**
  - `overridden_row_survives_preview_insert`: 덮어쓴 행이 `RowKind::Editable { overridden: Some(_) }`로 남고 행 수가 덮어쓰기 전과 같다.
  - `overridden_row_usages_from_preview`: 덮어쓴 키를 가리키는 매크로가 있으면 `usages`가 저장 전에도 1 이상이다.
  - `overridden_row_choices_from_override_location`: 덮어쓴 행의 `choices`가 덮어쓴 위치 기준이다(출처와 덮어쓴 위치의 선택지가 다른 입력으로 확인).
  - `sidebar_cache_reuses_only_when_narrowing`(`app_state.rs` 단위 테스트): `"hang"` → `"hanga"`이면 `false` 항목이 남고 `true` 항목은 지워진다. `"hanga"` → `"hang"`(짧아짐), 앞 검색어를 포함하지 않는 검색어, 리비전 변경이면 모두 비운다.
- [x] **Step 4: 실패 확인** `cargo test --workspace` → 위 테스트들이 실패한다.
- [x] **Step 5: 구현**(설계 3절)
- [x] **Step 6: 확인 명령 3개 통과**
- [x] **Step 7: 커밋** `feat: 저장 전 덮어쓰기 반영, 검색 재사용, 같은 줄 $ref 들여쓰기`(Task 1 체크박스 포함)

### Task 2: 수동 확인과 기록

- [ ] **Step 1:** `docs/manual-checklist.md`에 `## v1.7` 절을 쓴다(샌드박스 `target\xvm-fixture-v17`, `target\xvm-home-v17`). v1.4 알려진 한계 중 고친 항목과 v1.5 같은 줄 `$ref` 항목에 "(v1.7에서 고침)"을 붙인다.
- [ ] **Step 2:** Claude가 샌드박스 앱을 화면 조작해 확인하고, 결과를 이 계획의 "진행 결과"에 적는다.

## 진행 결과

(실행 후 채운다)
