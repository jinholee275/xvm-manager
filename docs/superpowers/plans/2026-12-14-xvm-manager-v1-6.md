# XVM Manager v1.6 구현 계획 — 내용으로 파일 찾기, 덮어쓴 행 안내 문구

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 검색 칸이 파일 목록도 내용으로 거르게 하고, 덮어쓴 행의 안내 문구를 고친다.

**Architecture:** 세션에 리비전 숫자를 더한다. 앱이 트리 필터를 파일마다 돌려 결과를 캐시한다. 문구는 로케일 키 하나로 바꾼다.

**Tech Stack:** Rust 2024, GPUI, 기존 워크스페이스

**Spec:** `docs/superpowers/specs/2026-12-14-xvm-manager-v1-6-design.md`

## Global Constraints

- 실제 XVM 폴더 `C:\Games\World_of_Tanks_ASIA\res_mods\configs\xvm`와 `%APPDATA%\XvmManager`는 건드리지 않는다. `--real`과 release 빌드는 쓰지 않는다.
- 의존 방향은 `xvm-app → xvm-session → xvm-store → xc-core`이고, GPUI는 `xvm-app`에만 둔다.
- 테스트 밖에서는 `unwrap`/`expect`를 쓰지 않는다. 사용자에게 보이는 문구는 5개 언어 `ui.toml`에 쓴다.
- TDD로 작업한다. `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`가 모두 통과해야 한다.
- 커밋은 Conventional Commits 형식이고, 설명과 본문은 한국어로 쓴다.

## Review Focus

1. 편집, 되돌리기, 저장 뒤 같은 검색어. 캐시가 낡은 결과를 보이면 안 된다. → 테스트 `sidebar_content_match_follows_edits`
2. 언어를 바꾼 뒤 같은 검색어. 설명 문구가 언어마다 달라 결과가 바뀌어야 한다. → 테스트 `sidebar_content_match_follows_language`
3. 파싱에 실패한 파일. 이름으로만 맞고 패닉이 없어야 한다. → `file_matches`가 `false`를 돌려준다(Task 1 Step 1 단위 테스트에 포함).

---

### Task 1: 내용으로 파일 찾기와 덮어쓴 행 문구

**Files:**
- Modify: `crates/xvm-session/src/session.rs`(`revision`)
- Modify: `crates/xvm-app/src/tree_model.rs`(`file_matches`)
- Modify: `crates/xvm-app/src/app_state.rs`(`sidebar_entries(&mut self)`, 캐시)
- Modify: `crates/xvm-app/src/views/sidebar.rs`, `crates/xvm-app/src/views/tree_view.rs`
- Modify: `crates/xvm-app/locales/{ko,en,ja,ru,zh-CN}/ui.toml`
- Test: `crates/xvm-session/tests/`(기존 파일 중 알맞은 곳), `crates/xvm-app/tests/app_state.rs`, `crates/xvm-app/tests/tree_model.rs`

**Interfaces:**
- Produces: `Session::revision(&self) -> u64`. 미리보기 캐시를 비우는 모든 곳에서 1씩 늘어난다.
- Produces: `pub(crate) fn file_matches(session: &Session, loaded: &LoadedFile, cat: &Catalog, help: &FileHelp, query: &str) -> bool`
- Produces: `AppState::sidebar_entries(&mut self) -> Vec<FileEntry>`

- [x] **Step 1: 실패하는 테스트 쓰기**
  - `revision_changes_on_edit_undo_save`(session): 값을 고치고, 되돌리고, 다시 고쳐 저장할 때마다 `revision()`이 커진다.
  - `sidebar_filter_matches_file_content`(app_state): `app.filter = "showselfdamage"`이면 `hitLog.xc`가 목록에 있다. 이 파일의 이름과 제목에는 그 글자가 없다.
  - `sidebar_filter_matches_inherited_rows`(app_state): `app.filter = "hitLogBackground.width"`이면 `battleLabelsTemplates.xc`가 목록에 있다.
  - 기존 `sidebar_filter_by_title`을 고친다. `"준 피해 기록"`은 이제 설명 내용으로 다른 파일과도 맞을 수 있다. `hitLog.xc`가 목록에 있는지만 확인하고, 개수 단언은 지운다.
  - `sidebar_content_match_follows_edits`(app_state): `hangar.xc`의 어떤 값을 다른 파일에 없는 글자(예: 숫자 `98765`)로 고치면 그 글자로 `hangar.xc`가 맞는다. 되돌리면 맞지 않는다. 고칠 키는 기존 테스트 헬퍼(`edit_premium` 등)를 참고해 고른다.
  - `sidebar_content_match_follows_language`(app_state): 한국어에서 설명 글자로 맞던 파일이, 언어를 `en`으로 바꾸면 같은 한국어 검색어로는 맞지 않는다(그 파일의 이름이나 제목과 겹치지 않는 설명 글자를 쓴다).
  - `overridden_row_text_uses_overridden_from`(tree_model 또는 row_text 단위 테스트): ko 카탈로그에서 `overridden_from`을 `{file}=a.xc`, `{path}=def.x`로 채우면 `"덮어씀(저장 전) · a.xc의 def.x에서 물려받던 값입니다."`가 된다. 5개 언어 모두 키가 있고 비어 있지 않다.
- [x] **Step 2:** 새 테스트가 실패하는지 확인한다.
- [x] **Step 3: 구현**
  - `revision`을 더한다.
  - `file_matches`는 `Filter::new(…)`의 `matched`가 비어 있지 않은지로 판단한다. 문서가 파싱되지 않았으면 `false`다.
  - `sidebar_entries`: 남기는 조건은 이름·제목 일치, 선택된 파일, `file_matches` 중 하나다. 캐시는 `(filter, lang, view_generation, session.revision())`이 같으면 파일별 결과를 재사용하고, `FileHelp`는 기존 `file_help` 캐시를 쓴다. `views/sidebar.rs`의 호출부도 맞춘다.
  - 로케일 `overridden_from`의 문구는 아래와 같다.
    - ko: `"덮어씀(저장 전) · {file}의 {path}에서 물려받던 값입니다."`
    - en: `"Override pending save · was inherited from {path} in {file}."`
    - ja: `"上書き済み（保存前）· {file} の {path} から継承していた値です。"`
    - ru: `"Переопределено (не сохранено) · значение наследовалось из {path} в {file}."`
    - zh-CN: `"已覆盖（未保存）· 原继承自 {file} 的 {path}。"`
  - `tree_view.rs`의 덮어쓴 행 둘째 줄과 툴팁은 이 키 하나를 쓴다. `overridden_pending`을 쓰는 곳이 더 없으면 키를 지우고, 로케일 키 테스트도 맞춘다.
- [x] **Step 4:** 확인 명령 3개를 통과시키고, 이 Task의 체크박스를 체크해 함께 커밋한다. 커밋 메시지는 `feat(xvm-app): 내용으로 파일 찾기와 덮어쓴 행 안내 문구`다.

### Task 2: 문서와 수동 확인

- [x] **Step 1:** `docs/manual-checklist.md`에 `## v1.6` 절을 쓴다. 샌드박스는 `target\xvm-fixture-v16`, `target\xvm-home-v16`이다. 아래 세 항목을 넣는다.
  - `showselfdamage` 검색 → `hitLog.xc`가 목록에 남는다.
  - 값 편집 뒤 그 값으로 검색 → 파일이 목록에 남는다.
  - 덮어쓴 행 문구 확인
  - v1.5 알려진 한계 "검색 칸은 왼쪽 파일 목록을…"은 "(v1.6에서 고침)"으로 바꾼다.
- [x] **Step 2:** Claude가 샌드박스 앱을 화면 조작해 확인하고, 결과를 이 계획의 "진행 결과"에 적는다.

## 진행 결과

- Task 1: Codex 워커가 구현했다(`8ffe401`). 테스트 499개, clippy, fmt 통과.
- Task 2: 샌드박스(`target\xvm-fixture-v16`, `target\xvm-home-v16`)에서 세 항목을 모두 확인했다.
  - `showselfdamage` 검색 → 목록에 `hitLog.xc`(준 피해 기록)만 남고, 고르면 `showSelfDamage` 행이 보였다.
  - `hangar.xc`의 `lowAmmoPercentage`를 `98765`로 고치고 `hitLog.xc`를 고른 채 `98765`를 검색 → `hangar.xc`가 남았다. 되돌리기 뒤 같은 검색 → `hangar.xc`가 빠졌다.
  - `def.hitLogBackground.width` 덮어쓰기 → 둘째 줄과 도움말 첫 줄이 “덮어씀(저장 전) · battleLabelsTemplates.xc의 def.hitLogBody.width에서 물려받던 값입니다.”로 보였다.
- 최종 리뷰(ecc:rust-reviewer): Critical·Important 없음, 병합 가능. Minor 4건 중 2건을 고쳤다.
  - 고침: `file_matches`가 파일마다 파일 맵을 다시 만들던 것(한 번 만들어 넘김), 캐시 적중 때 String을 할당하던 것.
  - 남김: 검색어 한 글자나 편집 한 번마다 제목·이름으로 맞지 않는 파일 전체를 다시 검사한다. default 프로필에서는 지연이 느껴지지 않았다. 큰 프로필에서 느리면 v1.7 후보로 본다.
  - 남김: `sidebar_filter_by_title`은 `준 피해 기록`이 다른 파일 설명에도 있어 정확한 목록을 단정할 수 없다. 포함 여부만 확인한다.
