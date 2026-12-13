# XVM Manager v1.5 구현 계획 — v1.4 확인에서 본 것 다듬기

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** v1.4 수동 확인에서 본 어긋남 다섯 가지를 고친다. 대상은 입력 칸 동기화, 상속 행 검색, 설명 대체, 덮어쓴 행의 원본 정보, `$ref` 줄 끝 주석이다.

**Architecture:** 코어(`xc-core`)에는 두 가지를 덧붙인다. 하나는 줄 끝 주석 뒤 삽입 규칙이고, 다른 하나는 `$ref` 대상이 주는 키 전체를 돌려주는 조회다. 나머지는 앱(`xvm-app`)의 행 모델, 필터, 도움말, 화면 수정이다. 세션 계층은 바꾸지 않는다.

**Tech Stack:** Rust 2024, GPUI(gpui-component), 기존 워크스페이스

**Spec:** `docs/superpowers/specs/2026-12-14-xvm-manager-v1-5-design.md`

## Global Constraints

- 실제 XVM 폴더 `C:\Games\World_of_Tanks_ASIA\res_mods\configs\xvm`는 읽지도 쓰지도 않는다. 확인은 샌드박스에서 하고, `config.toml`을 먼저 써서 출력해 확인한다. `%APPDATA%\XvmManager`는 건드리지 않는다. `--real`과 release 빌드는 쓰지 않는다.
- 의존 방향은 `xvm-app → xvm-session → xvm-store → xc-core`다. GPUI는 `xvm-app`에만 둔다.
- 코어는 덧붙이기만 한다. 기존 공개 함수의 시그니처는 그대로 둔다. `InsertPoint`에 필드를 더하는 것은 허용한다.
- `.xc` 바이트를 보존한다. 삽입 텍스트 밖의 바이트는 바뀌지 않는다.
- 테스트 밖에서는 `unwrap`/`expect`를 쓰지 않는다. 사용자에게 보이는 문구는 5개 언어 `ui.toml`에 쓴다.
- TDD로 작업한다. `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`가 모두 통과해야 한다.
- 커밋은 Conventional Commits 형식이다. 설명과 본문은 한국어로 쓴다.

## Review Focus

1. 쉼표 뒤 주석이 `/* */`이거나, 주석 뒤 같은 줄에 다른 멤버가 오는 경우. 기존 규칙(쉼표 앞 삽입)을 그대로 따라야 한다. → Task 1 테스트 `insert_after_comma_block_comment_uses_old_rule`
2. 줄 끝 주석 뒤 삽입에서 여러 키를 한 번에 저장하는 경우. 키마다 한 줄씩 끝에 쉼표를 달고, 원래 순서를 지켜야 한다. → Task 1 테스트 `insert_after_line_comment_multiple_keys`
3. 줄 끝 주석 뒤 삽입을 `verify_with`가 받아들이고, 그 밖의 바이트 변경은 거부해야 한다. → Task 1 테스트 `verify_accepts_insert_after_line_comment`
4. 설명 대체에서 자기 설명이 있는 직접 키. 자기 설명이 우선해야 한다. → Task 2 테스트 `own_help_wins_over_ref_source_help`
5. 되돌리기 직후 IME 조합 중인 칸. 조합 중에는 되돌리기가 이미 막혀 있다. 강제 동기화가 조합 중인 글자를 지우면 안 된다. → Task 2 Step 3 판단 함수 테스트 `force_sync_skips_composing`

---

### Task 1: 코어 — 줄 끝 주석 뒤 삽입과 `$ref` 제공 키 조회

**Files:**
- Modify: `crates/xc-core/src/insert.rs`(`InsertPoint`, `ref_insert_point`, `insertion_text`와 그 테스트)
- Modify: `crates/xc-core/src/verify.rs`(테스트만. 위치 규칙이 `ref_insert_point().offset`을 쓰므로 코드 변경은 필요할 때만 한다)
- Modify: `crates/xc-core/src/semantic.rs`(`ref_provided` 추가와 테스트)

**Interfaces:**
- Produces: `InsertPoint { offset: usize, sep: String, after_line_comment: bool }`
- Produces: `Workspace::ref_provided(&self, at: &Location) -> Vec<Inherited>`. `$ref` 대상이 주는 실제 키 전체와 각 키의 원본 위치를 준다. `inherited`와 달리 로컬에 있는 키도 빼지 않는다. `$ref`가 없거나 해석에 실패하면 빈 Vec이다.

- [x] **Step 1: 실패하는 테스트 쓰기**(`insert.rs` tests)
  - 기존 `insert_after_ref_with_trailing_comment_preserves_bytes`를 새 동작으로 바꾼다. 입력은 `"{\n  \"$ref\": { \"path\":\"def.a\" }, // note\n  \"b\": 1\n}"`이고, 결과는 `"{\n  \"$ref\": { \"path\":\"def.a\" }, // note\n  \"a\": 1,\n  \"b\": 1\n}"`이어야 한다. `point.after_line_comment == true`이고 `point.offset == src.find(" // note").unwrap() + " // note".len()`이어야 한다(줄바꿈 바로 앞).
  - `insert_after_line_comment_multiple_keys`: 같은 입력에 `[("a","1"),("c","2")]`를 넣으면 결과가 `…// note\n  "a": 1,\n  "c": 2,\n  "b": 1\n}`이어야 한다.
  - `insert_after_line_comment_crlf`: CRLF 파일에서는 offset이 `\r` 앞이고, 텍스트는 `\r\n  "a": 1,`이어야 한다.
  - `insert_after_comma_block_comment_uses_old_rule`: `}, /* note */\n`이나 `}, // x`(주석 없이 같은 줄에 다른 멤버, 예 `}, "b": 1 // x`)이면 `after_line_comment == false`이고 결과는 기존과 같아야 한다.
  - `insert_last_member_with_comment_unchanged`: `}  // note\n}`(쉼표 없음)이면 기존 규칙(`after_line_comment == false`)을 따라야 한다.
- [x] **Step 2:** `cargo test -p xc-core insert` — 새 테스트가 실패하는지 확인한다.
- [x] **Step 3: 구현.** `ref_insert_point`는 `$ref` 값 `}` 뒤에서 같은 줄을 본다. `[ \t]*,[ \t]*//[^\n]*`가 그 줄의 끝(`\r?\n`)까지 이어지면 `offset`을 줄바꿈 바로 앞(`\r\n`이면 `\r` 앞)에 두고 `after_line_comment = true`로 한다. 이때 `sep`은 줄바꿈과 `$ref` 줄의 들여쓰기다. 여러 줄 규칙과 같다. `insertion_text`는 `after_line_comment`이면 각 항목을 `<sep>"key": value,` 꼴로 만들고, 아니면 기존 꼴로 만든다.
- [x] **Step 4: verify 테스트**(`verify.rs` tests). `verify_accepts_insert_after_line_comment`에서는 위 입력에 키 `a`를 끼운 결과를 `verify_with`가 받아들여야 한다. 같은 결과에서 주석 글자 하나를 바꾸면 거부해야 한다. 실패하면 `verify_with`의 위치·노드 비교를 고친다. 바깥 바이트 검사 규칙은 그대로 둔다.
- [x] **Step 5: `ref_provided` 테스트**(`semantic.rs` tests). `ref_provided_includes_local_keys`에서는 `T` fixture의 `x`(`{"$ref":{"path":"def.mid"}, "c":5}`)에 대해, 대상이 주는 키 전체가 원본 위치와 함께 나와야 한다. 로컬에도 있는 키(대상에 있다면)도 포함되어야 한다. `$ref`가 없는 객체는 빈 Vec이다.
- [x] **Step 6: 구현.** `inherited_in`의 키 목록을 거르지 않은 판을 공개한다. 내부 공통 함수로 나누어 `inherited`와 함께 쓴다.
- [x] **Step 7:** 확인 명령 3개를 통과시키고 커밋한다. `feat(xc-core): $ref 줄 끝 주석 뒤 삽입과 제공 키 조회`

### Task 2: 앱 — 검색, 설명 대체, 덮어쓴 행 원본 정보, 입력 칸 동기화

**Files:**
- Modify: `crates/xvm-app/src/tree_model.rs`(`RowKind::Editable.overridden`, `Filter::new`, `FileHelp::new`)
- Modify: `crates/xvm-app/src/views/tree_view.rs`(덮어쓴 행 둘째 줄과 [원본으로 이동])
- Modify: `crates/xvm-app/src/views/editors.rs`, `crates/xvm-app/src/views/mod.rs`, `crates/xvm-app/src/views/status.rs`(되돌리기·다시 실행 뒤 강제 동기화)
- Test: `crates/xvm-app/tests/tree_model.rs`, `crates/xvm-app/tests/app_state.rs`

**Interfaces:**
- Consumes: `Workspace::ref_provided(&Location) -> Vec<Inherited>`(Task 1)
- Produces: `RowKind::Editable { …, overridden: Option<Location> }`. 덮어쓴 행이면 상속 원본 위치(객체 경로 + 키)가 들어가고, 아니면 `None`이다. 기존 `overridden: true` 비교는 모두 `overridden.is_some()`으로 바꾼다.

- [x] **Step 1: 실패하는 테스트 쓰기**(`tests/tree_model.rs`, 기존 v1.4 덮어쓰기 테스트의 fixture·헬퍼를 쓴다)
  - `filter_matches_inherited_row_by_full_path`: `markersAliveExtended.xc`에서 필터를 `damageText.enabled`로 걸면 `ally.damageText.enabled` 상속 행이 보여야 한다. 지금은 키 이름 `enabled`만 대조하므로 실패한다.
  - `filter_by_parent_name_shows_inherited_children`: 필터를 `damageText`로 걸면 `ally.damageText` 아래 상속 행(예: `enabled`)이 보여야 한다.
  - `saved_direct_key_uses_ref_source_help`: `minimapLines.xc`에서 `lines.vehicle.0.inmeters`(Index 0)를 덮어쓰고 저장한 세션이 대상이다. 그 행의 `help`는 저장 전 상속 행의 `help`와 같아야 하고 `Some`이어야 한다.
  - `own_help_wins_over_ref_source_help`: `$ref` 객체의 직접 키 가운데 자기 설명 패턴이 있는 키(예: `lines.vehicle.0.from`)는 자기 설명을 그대로 보여야 한다. 지금 보이는 값과 같아야 한다.
  - `overridden_row_keeps_source_location`: `battleLabelsTemplates.xc` `def.hitLogBackground.width`를 덮어쓰면 행이 `RowKind::Editable { overridden: Some(loc), .. }`이고, `loc`는 덮어쓰기 전 `RowKind::Inherited { source }`의 `source`와 같아야 한다.
- [x] **Step 2:** `cargo test -p xvm-app --test tree_model` — 새 테스트가 실패하는지 확인한다.
- [x] **Step 3: 구현**
  - `Filter::new`: 상속 행의 이름 일치는 덮어쓰기 여부와 관계없이 `matches(&inherited_path.to_string())`으로 한다.
  - `FileHelp::new`: `$ref`가 있는 객체 `path`에 대해 `ref_provided`로 원본 위치 맵을 만든다. 직접 자식 키에 자기 설명(`desc.describe(file, child)`)이 없고 맵에 그 키가 있으면 원본 위치의 설명을 쓴다.
  - 덮어쓴 행: `overridden: Some(source.clone())`. `tree_view.rs`의 둘째 줄은 `overridden_pending` 문구와 기존 상속 안내 문구(`inherited_text(cat, source)`)를 ` · `로 잇는다. 오른쪽에는 상속 행과 같은 [원본으로 이동] 버튼을 편집 칸 뒤에 둔다. 툴팁에도 두 문구를 넣는다.
  - 입력 칸 동기화: 판단 함수 `fn should_sync_input(model_changed: bool, focused: bool, composing: bool, force: bool) -> bool`(`editors.rs`, `pub(crate)`)을 둔다. 규칙은 `model_changed && !composing && (!focused || force)`다. `force`는 화면 상태의 한 번짜리 플래그다. 되돌리기·다시 실행(단축키 `on_undo`/`on_redo`와 상태 줄 버튼)이 실제로 세션을 바꾼 뒤 켜고, 다음 렌더에서 편집기를 맞춘 뒤 끈다. 판단 함수 단위 테스트는 `editors.rs`에 둔다. `force_sync_when_focused`(true, true, false, true → true), `force_sync_skips_composing`(true, true, true, true → false), `no_sync_when_focused_without_force`(true, true, false, false → false)다.
- [x] **Step 4:** 확인 명령 3개를 통과시키고 커밋한다. `feat(xvm-app): 상속 행 검색·설명 대체·덮어쓴 행 원본 정보·되돌리기 뒤 입력 칸 동기화`

### Task 3: 문서와 수동 확인

**Files:**
- Modify: `docs/manual-checklist.md`(`## v1.5` 절 추가, v1.4 알려진 한계 갱신)
- Modify: `README.md`(바뀐 동작이 사용 안내에 있으면 그 부분만)

- [x] **Step 1:** 체크리스트 `## v1.5` 절을 쓴다. 다섯 항목 각각에 샌드박스 확인 방법과 기대 결과를 적는다.
  - 5번은 저장 뒤 바이트 비교로 확인한다. fixture에 해당 모양이 없으므로 샌드박스 사본 파일 하나에 줄 끝 주석을 손으로 넣어 만든다.
  - v1.4 알려진 한계에서 고친 두 줄(주석 위치, 덮어쓴 행 원본 정보)은 지우거나 "v1.5에서 고침"으로 바꾼다. 남는 한계("쉼표 없는 마지막 `$ref`의 줄 끝 주석", 블록 주석)는 적는다.
- [x] **Step 2:** 커밋한다. `docs: v1.5 수동 체크리스트`
- [x] **Step 3:** 체크리스트를 확인한다(v1.4와 같이 Claude가 샌드박스 앱을 화면 조작해 확인한다). 결과를 이 계획의 "진행 결과"에 적는다.

## 진행 결과

**확인 결과**

- 구현은 Orca Codex 워커 하나가 맡았다. Task 1은 새 작업으로 시작했고, Task 2는 그 워커에 1차 이어 맡기기로 넘겼다.
  - Task 1: `ca512fe`
  - Task 2: `bbdb9b7`
  - 두 Task 모두 Claude 검토를 통과했다.
- Task 3은 Claude가 맡았다.
  - 체크리스트: `4e187ff`
  - 확인 방법: 2026-12-14에 샌드박스 앱(`target/xvm-home-v15`, root = `target/xvm-fixture-v15`)을 화면 조작해 v1.5 절 5개 항목을 모두 통과로 확인했다.
  - 5번 항목은 바이트 비교로 확인했다. `// note` 뒤에 `\r\n      "width": 400,`(21바이트)가 들어갔고, 나머지 바이트는 저장 전과 같았다.
- 최종 리뷰(전체 브랜치) 판정은 "머지"였다. Minor 3건 중 2건은 `0b10fcf`에서 고쳤다.
  - 주석 뒤 삽입이 원본 줄바꿈으로 시작하는지 검사한다.
  - IME 조합 중에는 강제 동기화를 다음 렌더로 미룬다.
  - 나머지 1건(같은 줄 `{ "$ref"` 들여쓰기)은 체크리스트의 알려진 한계에 적었다.
- 테스트 492개가 통과했고, clippy 경고와 fmt 차이는 없다.
- 실제 XVM 폴더는 열지도 고치지도 않았다.

**확인 중 본 것**

- Git Bash의 `sed -i`가 CRLF `.xc` 파일을 LF로 바꿔 버렸다. 샌드박스 사본이라 fixture 복사본으로 되돌렸다. `.xc`를 손으로 고칠 때는 `perl -pi`처럼 바이트를 그대로 두는 도구를 쓴다.
- 덮어쓴 행의 둘째 줄에 붙는 상속 안내 문구가 "원본으로 이동하여 편집할 수 있습니다."로 끝난다. 덮어쓴 행은 이미 그 자리에서 편집할 수 있으므로, 이 행에서는 문구가 조금 어색하다(다음 버전 후보).
