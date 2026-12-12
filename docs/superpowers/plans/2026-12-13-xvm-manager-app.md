# XVM Manager 앱(GPUI 스파이크 · xvm-app) 구현 계획

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 코어(`xc-core`·`xvm-store`·`xvm-session`) 위에 GPUI 데스크톱 앱 `xvm-app`을 만들어, 사용자가 XVM 설정을 화면에서 안전하게 편집·저장하게 한다.

**Architecture:** 새 bin 크레이트 `crates/xvm-app`. GPUI 의존성은 이 크레이트에만 둔다. 화면 밖 로직(경로·설정·실행 모드, 한글 메시지, 트리 행 모델, 숫자 입력 검증, 게임 감지)은 GPUI를 쓰지 않는 모듈로 분리해 단위 테스트한다. GPUI 뷰는 그 모델을 그리기만 하고, 수동 체크리스트로 확인한다.

**Tech Stack:** Rust (edition 2024, 툴체인 1.100.1), `gpui` 0.3.x(crates.io, 2026-12-09 독립 저장소 배포. 필요하면 `gpui_platform`도 함께), `gpui-component`(버전은 Task 1에서 고정), `serde`/`toml`, `tracing`/`tracing-subscriber`/`tracing-appender`, `sysinfo`, dev: `tempfile`.

**Spec:** `docs/superpowers/specs/2026-12-13-xvm-manager-design.md` (§3.4, §3.5, §4, §5, §6, §7)

**선행 계획:** `docs/superpowers/plans/2026-12-13-xvm-manager-core.md` (완료). 그 문서의 "진행 현황"과 "코어 구현에서 앱 계획으로 넘긴 항목"을 이 계획이 이어받는다.

**작업 지침:** `AGENTS.md`

## Global Constraints

- 개발 중에는 앱을 **샌드박스 루트로만** 실행한다. `--real` 플래그와 릴리스 빌드로 실제 폴더 `C:\Games\World_of_Tanks_ASIA\res_mods\configs\xvm`를 열지 않는다. 에이전트가 앱을 띄울 때는 `XVM_MANAGER_HOME`을 scratch 폴더로 지정하고, 그 안의 `config.toml` `root`를 `tests/fixtures/xvm`의 사본으로 둔다.
- 자동 테스트는 `TempDir`만 쓴다. `%APPDATA%`와 실제 폴더를 열지 않는다.
- GPUI와 gpui-component 의존성은 `crates/xvm-app`에만 둔다. **서로 호환되는 커밋 쌍(또는 버전 쌍)으로 함께 고정한다**(스펙 §3.4).
- `unwrap`/`expect`는 테스트 밖에서 쓰지 않는다(워크스페이스 lint).
- 사용자에게 보이는 문구는 한국어다. 파싱 실패, 저장 실패, 충돌 메시지에는 원본이 실제로 그대로일 때 **"원본 파일은 변경되지 않았습니다"**를 함께 표시한다(스펙 §5).
- 로그는 `tracing`으로 `%APPDATA%\XvmManager\logs\`에 파일로 남긴다(스펙 §5).
- 설정 파일은 `%APPDATA%\XvmManager\config.toml`, 기본 루트는 `C:\Games\World_of_Tanks_ASIA\res_mods\configs\xvm`이다(스펙 §3.5).
- 백업 폴더는 `%APPDATA%\XvmManager\backups`이고, 반드시 XVM 루트 밖에 있어야 한다.
- 게임 프로세스 이름은 `WorldOfTanks.exe`다(스펙 §3.4).
- v1 범위 밖(스펙 §1): `$ref` 상속 키 오버라이드, 매크로를 리터럴로 바꾸기, 백업 복원 UI, 키·배열 요소 추가와 삭제.

## Review Focus

1. **저장하지 않은 변경이 있는 채로 창 닫기:** 확인 대화상자 없이 편집이 사라지면 안 된다 → Task 9 (`close_guard` 테스트)
2. **숫자 칸에 잘못된 값 입력(`1e5`, `abc`, 빈 값, 공백):** 값을 바꾸지 않고 오류 표시만 한다 → Task 5 (`number_input_rules` 테스트)
3. **한글 조합 중 Enter·Esc·포커스 이동:** 조합 중인 글자가 사라지거나 반쯤 확정된 채 저장되면 안 된다 → Task 1 체크리스트, Task 8 입력 확정 규칙
4. **`config.toml`이 깨졌거나 루트 경로가 없을 때:** 기본 경로로 조용히 바뀌지 않고, 한국어 오류 화면을 보여 준다 → Task 3 (`malformed_config_is_error`, `missing_root_is_error`)
5. **디버그 빌드가 실수로 실제 폴더를 여는 경우:** `--real` 없이는 샌드박스만 열고, 창 제목에 모드가 보인다 → Task 3 (`debug_defaults_to_sandbox`)

---

## 파일 구조

```
crates/xvm-app/
  Cargo.toml
  examples/ime_spike.rs     Task 1 스파이크 (계속 유지: 회귀 확인용)
  src/main.rs               창, 테마, 한글 폰트, 진입점, 오류 화면
  src/lib.rs                비-GPUI 모듈 공개(테스트용): env, messages, tree_model, input_rules, game
  src/env.rs                AppPaths, AppConfig, RunMode, resolve_root, prepare_sandbox, init_logging
  src/messages.rs           한글 사용자 메시지
  src/tree_model.rs         Row/RowKind/TreeState/FileView, rows(), reveal()
  src/input_rules.rs        parse_number_input, normalize_color_input
  src/game.rs               ProcessProbe, SysinfoProbe, game_running()
  src/app_state.rs          AppState (Session 보유, 선택 파일, 트리 상태, 검색어, 배너, 대화상자 상태)
  src/views/sidebar.rs      프로필 선택, 파일 목록(● 변경, ⚠ 파싱 실패), 검색창
  src/views/tree_view.rs    가상 리스트, 들여쓰기, 행 렌더
  src/views/editors.rs      bool·number·string·color 편집기
  src/views/status.rs       변경 수, 되돌리기/다시 실행, 변경 내역 보기, 저장, 백업 폴더 열기
  src/views/dialogs.rs      diff 미리보기, 저장 결과, 충돌, 프로필 전환 확인, 닫기 확인
docs/superpowers/spikes/<실행 날짜>-gpui-ime.md   Task 1 결과와 API 요약
docs/manual-checklist.md                         Task 10 수동 확인 목록
```

---

### Task 1: GPUI 스파이크 (진행 여부 관문, 사람 확인 포함)

**Files:**
- Create: `crates/xvm-app/Cargo.toml`, `crates/xvm-app/src/main.rs`(빈 창만 띄우는 최소본), `crates/xvm-app/examples/ime_spike.rs`
- Create: `docs/superpowers/spikes/<실행 날짜>-gpui-ime.md`

**Interfaces:**
- Produces: 고정된 `gpui`/`gpui-component` 버전(또는 git rev 쌍), 그리고 스파이크 문서의 **"API 요약"** 절. 이후 Task는 이 절에 적힌 실제 타입·함수 이름을 쓴다. 다룰 항목: 창 열기와 제목 설정, 테마 초기화, 폰트 지정, 텍스트 입력과 변경·확정 이벤트, 조합 중 여부 확인 방법, 체크박스, 색상 선택기, 드롭다운/선택, 대화상자/모달, 알림(toast), 가상 리스트(`uniform_list` 등)와 스크롤 이동, 키 바인딩·액션, 창 닫기 요청 가로채기.

- [x] **Step 1: 의존성 고정 규칙에 따라 버전을 정한다**
  1. `gpui`는 crates.io 최신 0.3.x를 쓴다. 0.3 문서가 플랫폼 크레이트(`gpui_platform` 등)를 따로 요구하면 함께 추가한다.
  2. `gpui-component`는 crates.io 버전 중, 의존하는 `gpui`가 1번과 같은 버전으로 해석되는 가장 높은 버전을 고른다. `cargo tree -p xvm-app -i gpui`에 `gpui`가 하나만 나와야 한다.
  3. 그런 버전이 없으면, gpui-component 저장소의 최신 커밋과 그 `Cargo.toml`에 적힌 gpui git rev를 **둘 다 git rev로** 고정한다.
  4. 고른 버전과 이유를 `Cargo.toml` 주석과 스파이크 문서에 적는다.

  Run: `cargo build -p xvm-app --examples` → 성공. `cargo tree -p xvm-app -i gpui -e normal`에 gpui 버전이 하나만 나온다.

- [x] **Step 2: `examples/ime_spike.rs` 작성** — 창 하나(제목 "XVM IME 스파이크", 폰트 "Malgun Gothic")에 다음을 둔다.
  - 텍스트 입력 1개와 "확정된 값: …" 라벨. 확정은 Enter 또는 포커스 이탈이고, 조합 중에는 확정하지 않는다.
  - 체크박스 1개, 색상 선택기 1개.
  - 10,000행 가상 리스트(각 행 `"행 {i} — 한글 설명"`).
  - 창 수준 Enter/Esc 단축키(누르면 라벨에 "단축키 실행"). 조합 중에는 가로채지 않는지 보려는 장치다.

  Run: `cargo run -p xvm-app --example ime_spike` → 창이 뜬다(에이전트는 스크린샷으로 확인).

- [x] **Step 3: 사람 확인 체크포인트 (Windows 11, Microsoft 한국어 IME)** — 실행자는 여기서 멈추고 사용자에게 아래 항목 확인을 요청한다. 결과를 스파이크 문서 표에 그대로 적는다.
  1. "한글" 입력 중 조합 글자가 입력창 안에 보인다.
  2. 스페이스, Enter, 마침표 입력으로 조합이 확정된다.
  3. 조합 중 백스페이스가 자모 단위로 지운다.
  4. 조합 중 다른 칸을 클릭하면 조합이 확정된다(글자가 사라지지 않는다).
  5. 조합 중 Enter/Esc를 눌러도 조합 중인 글자가 사라지지 않고 확정된다(한국어 IME는 확정 후 키를 앱에 넘기므로 단축키가 함께 실행되는 것은 정상).
  6. 후보창이나 조합 표시가 입력 위치 근처에 뜬다.
  7. 체크박스와 색상 선택기가 동작한다.
  8. 10,000행 리스트를 빠르게 스크롤해도 끊기지 않는다.

- [x] **Step 4: 관문 판정**
  - 1~5번이 모두 통과하면 **진행**한다. 6~8번은 실패해도 진행하되 문서에 적는다.
  - 1~5번 중 하나라도 실패하면 더 새로운 gpui/gpui-component 쌍(예: `TranslateMessage` 수정이 들어간 rev)으로 한 번 다시 시도한다.
  - 그래도 실패하면 **중단하고 사용자에게 보고한다.** UI 프레임워크를 바꿀지는 사용자가 결정한다(스펙 §7.1: 코어 3개 크레이트는 그대로 둔다).

- [x] **Step 5: 스파이크 문서 완성** — 고정한 버전, 확인 결과 표, "API 요약" 절(위 Interfaces 목록의 실제 이름), 알려진 제약을 적는다.

- [x] **Step 6: 커밋** — `feat(xvm-app): GPUI 스파이크와 의존성 고정`

---

### Task 2: 코어 이월 항목

**Files:**
- Modify: `crates/xc-core/src/semantic.rs`, `crates/xvm-store/src/backup.rs`, `crates/xvm-store/src/error.rs`, `crates/xvm-session/src/session.rs`, `crates/xvm-session/src/save.rs`
- Test: 각 크레이트의 기존 테스트 파일

**Interfaces:**
- Produces:
  - `Semantic::usages`가 매크로가 원본인 상속 키까지 센다(아래 규칙).
  - `Workspace`의 파일 이름 조회가 정확히 일치하는 이름이 없을 때 ASCII 대소문자를 무시하고 다시 찾는다.
  - `StoreError::BackupInsideRoot(PathBuf)`: `BackupStore::ensure_initial_snapshot`과 `begin`이 백업 폴더가 XVM 루트 안에 있으면 이 오류를 낸다.
  - `Session::switch_profile`이 `list_profiles`에 없는 이름이면 선로드 전에 `SessionError::Store(StoreError::UnknownProfile(name))`을 낸다.
  - `Session::can_undo(&self) -> bool`, `Session::can_redo(&self) -> bool`

- [x] **Step 1: 실패하는 테스트**

```rust
// xc-core semantic
#[test] fn usages_count_inheritor_of_macro_sourced_key() {
    // "t.xc": {"c": {"v": 1}, "def": {"base": {"k": ${"c.v"}}}, "x": {"$ref": {"path": "def.base"}}}
    // usages(t.xc, c.v) == 2   // def.base.k(매크로) + x.k(상속)
}
#[test] fn file_lookup_ignores_ascii_case() {
    // "hangar.xc" 문서 + "@xvm.xc": {"h": ${"Hangar.xc":"hangar"}} → analyze().diagnostics 비어 있음
}
// xvm-store
#[test] fn backup_dir_inside_root_is_rejected() {
    // BackupStore::new(root.path().join("bk")).ensure_initial_snapshot(&root) → Err(BackupInsideRoot(_)); begin(&root)도 같은 오류
}
// xvm-session
#[test] fn switch_to_unlisted_profile_is_unknown() { /* switch_profile("nope") → Err(Store(UnknownProfile("nope"))), xvm.xc 바이트 불변 */ }
#[test] fn can_undo_redo_follow_stacks() { /* 처음 false/false → set 후 true/false → undo 후 false/true */ }
```

- [x] **Step 2: 실패 확인** — Run: `cargo test --workspace` → 위 5개 FAIL 또는 컴파일 실패

- [x] **Step 3: 구현**
  - 상속 간선의 `to`는 `source.k`를 `resolve`한 최종 위치로 바꾼다. 해석이 실패하면 지금처럼 `source.k`로 둔다.
  - 대소문자를 무시하는 조회는 해석 단계에만 적용하고, 진단 메시지에는 원래 표기를 쓴다.
  - 백업 폴더가 루트 안인지는 정규화한 경로끼리 비교한다. 폴더가 아직 없으면 존재하는 가장 가까운 상위 폴더로 판단한다.

- [x] **Step 4: 통과 확인** — Run: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` → PASS, 경고 0

- [x] **Step 5: 커밋** — `fix: 앱 계획으로 넘긴 코어 항목 반영`

---

### Task 3: 경로 · 설정 · 실행 모드 · 로그 (`env.rs`)

**Files:**
- Create: `crates/xvm-app/src/env.rs`, `crates/xvm-app/src/lib.rs`
- Modify: `crates/xvm-app/Cargo.toml` (`serde`, `toml`, `tracing`, `tracing-subscriber`, `tracing-appender`, `thiserror`; dev `tempfile`)

**Interfaces:**
- Produces:
  - `pub struct AppPaths { pub base: PathBuf, pub config_file: PathBuf, pub backups_dir: PathBuf, pub logs_dir: PathBuf, pub sandbox_root: PathBuf }`
    - `AppPaths::new(base)`: `config.toml`, `backups`, `logs`, `sandbox\xvm`
    - `AppPaths::from_env() -> Result<AppPaths, EnvError>`: `XVM_MANAGER_HOME`이 있으면 그것을, 없으면 `%APPDATA%\XvmManager`를 base로 쓴다
  - `pub struct AppConfig { pub root: PathBuf }`. TOML 형식은 `root = '...'`이다.
    - `AppConfig::load(path) -> Result<AppConfig, EnvError>`: 파일이 없으면 기본 루트, 형식이 깨졌으면 `Err(EnvError::BadConfig)`
  - `pub enum RunMode { Sandbox, Real }`
  - `pub fn resolve_root(args: &[String], paths: &AppPaths, config: &AppConfig, debug_build: bool) -> Result<(PathBuf, RunMode), EnvError>`
    - 디버그 빌드에서 `--real`이 없으면 `(sandbox_root, Sandbox)`이고, 샌드박스가 없으면 `prepare_sandbox(config.root, sandbox_root)`로 만든다
    - 디버그 빌드에서 `--real`이 있거나 릴리스 빌드이면 `(config.root, Real)`이다
    - 고른 루트에 `xvm.xc`가 없으면 `Err(EnvError::MissingRoot(path))`다
  - `pub fn prepare_sandbox(src_root: &Path, dst_root: &Path) -> Result<(), EnvError>`: `*.xc`를 재귀로 바이트 그대로 복사하고, `py_macro`는 건너뛰고, 원본은 읽기만 한다
  - `pub fn init_logging(logs_dir: &Path) -> Result<tracing_appender::non_blocking::WorkerGuard, EnvError>`: 일 단위 파일 `xvm-manager.log`
  - `EnvError`는 thiserror로 정의하고 한국어 메시지를 쓴다

- [x] **Step 1: 실패하는 테스트** (모두 `TempDir`)

```rust
#[test] fn paths_from_base() { /* AppPaths::new(b): config_file == b/"config.toml", sandbox_root == b/"sandbox"/"xvm" */ }
#[test] fn missing_config_uses_default_root() { /* load(없는 경로).root == r"C:\Games\World_of_Tanks_ASIA\res_mods\configs\xvm" */ }
#[test] fn malformed_config_is_error() { /* "root = " → Err(BadConfig) */ }
#[test] fn debug_defaults_to_sandbox() {
    // config.root = fixture 사본(src), debug=true, args=[] → (paths.sandbox_root, Sandbox),
    // sandbox에 default/hangar.xc가 있고 src 바이트와 같다, src의 mtime 불변
}
#[test] fn real_flag_or_release_uses_config_root() { /* debug+["--real"] → (src, Real); release+[] → (src, Real) */ }
#[test] fn missing_root_is_error() { /* release, config.root = 빈 폴더 → Err(MissingRoot) */ }
#[test] fn existing_sandbox_is_not_overwritten() { /* 샌드박스 파일을 고친 뒤 다시 resolve → 고친 내용 유지 */ }
```

- [x] **Step 2: 실패 확인** → **Step 3: 구현** → **Step 4: `cargo test -p xvm-app` PASS**
- [x] **Step 5: 커밋** — `feat(xvm-app): 경로·설정·실행 모드·로그`

---

### Task 4: 한글 사용자 메시지 (`messages.rs`)

**Files:**
- Create: `crates/xvm-app/src/messages.rs`

**Interfaces:**
- Consumes: `SessionError`, `StoreError`, `FileSaveResult`, `SaveReport`, `ParseError { line, column, message }`, `EnvError`
- Produces:
  - `pub const UNTOUCHED: &str = "원본 파일은 변경되지 않았습니다.";`
  - `pub fn parse_error(file: &str, e: &ParseError) -> String`: `"{file} {line}행 {column}열을 읽지 못했습니다: {message}. 이 파일은 읽기 전용으로 엽니다. {UNTOUCHED}"`
  - `pub fn save_result(file: &str, r: &FileSaveResult) -> String`
    - `Saved` → `"{file}: 저장했습니다."`
    - `Conflict` → `"{file}: 다른 프로그램이 파일을 바꿨습니다. 다시 불러오거나 취소하세요. {UNTOUCHED}"`
    - `VerifyFailed` → `"{file}: 저장 전 검증에 실패해 저장하지 않았습니다. {UNTOUCHED}"`
    - `Failed { message, .. }` → `"{file}: {message}"` (세션이 만든 문구를 그대로 쓴다)
  - `pub fn save_summary(r: &SaveReport) -> String`: `"N개 파일 저장, M개 실패"`. `backup_error`가 있으면 다음 줄에 `"백업 기록 경고: {e}"`를 붙인다.
  - `pub fn session_error(e: &SessionError) -> String`: 변형마다 한 문장. `Dirty`는 `"저장하지 않은 변경이 있어 프로필을 바꿀 수 없습니다."`, `SwitchedBackupIncomplete`는 `"프로필은 바뀌었지만 백업 기록을 마무리하지 못했습니다: {msg}"`, `ReadOnlyFile`은 `"읽기 전용 파일이라 편집할 수 없습니다."`
  - `pub fn env_error(e: &EnvError) -> String`

- [x] **Step 1: 실패하는 테스트** — 변형마다 문구를 단언한다.
  - `parse_error`, `Conflict`, `VerifyFailed`에는 `UNTOUCHED`가 들어 있다.
  - `Failed { original_untouched: false }`이면 결과에 `UNTOUCHED`가 없다.
  - `save_summary`에서 `backup_error`가 있을 때만 경고 줄이 붙는다.
  - `session_error(Dirty)`가 위 문장과 정확히 같다.
- [x] **Step 2: 실패 확인** → **Step 3: 구현** → **Step 4: PASS**
- [x] **Step 5: 커밋** — `feat(xvm-app): 한글 사용자 메시지`

---

### Task 5: 트리 행 모델과 입력 규칙 (`tree_model.rs`, `input_rules.rs`)

**Files:**
- Create: `crates/xvm-app/src/tree_model.rs`, `crates/xvm-app/src/input_rules.rs`
- Test: 같은 파일 단위 테스트 + `crates/xvm-app/tests/tree_model.rs`(fixture를 `TempDir`로 복사해 `Session::open`)

**Interfaces:**
- Consumes: `Session`(`files`, `workspace`, `semantic`, `pending_text`, `search`), `Workspace::inherited(&Location) -> Vec<Inherited { key, source }>`, `classify`, `Location { file, path }`, `NodePath`, `messages::parse_error`
- Produces:
  - `pub enum RowKind`
    - `Object { expanded: bool, len: usize }`
    - `Array { expanded: bool, len: usize }`
    - `Editable { ty: ValueType, text: String, dirty: bool }`
    - `Null`
    - `Macro { target: Option<Location>, preview: String, error: Option<String> }`
    - `RefSource { file: Option<String>, path: String }`
    - `Inherited { source: Location, preview: String }`
  - `pub struct Row { pub path: NodePath, pub depth: usize, pub label: String, pub kind: RowKind, pub description: Option<String>, pub usages: usize }`
  - `pub struct TreeState`(파일 하나의 펼침 상태): `toggle(&mut self, &NodePath)`, `is_expanded(&self, &NodePath) -> bool`, `reveal(&mut self, &NodePath)`(조상을 모두 펼친다)
  - `pub enum FileView { Rows(Vec<Row>), ParseFailed { message: String } }`
  - `pub fn rows(session: &Session, file: &str, state: &TreeState, filter: Option<&str>) -> FileView`
  - `pub fn parse_number_input(input: &str) -> Result<String, String>`: 앞뒤 공백을 자른 뒤 `^-?\d+(\.\d+)?$`이면 그 문자열을, 아니면 `Err("숫자만 입력할 수 있습니다 (예: 10, -2.5)")`
  - `pub fn normalize_color_input(input: &str) -> Result<String, String>`: `#`/`0x` 접두사를 떼고 6자리 hex면 그대로, 아니면 `Err("색상은 6자리 16진수입니다 (예: FF6655)")`

규칙:
- 루트 노드는 행으로 만들지 않고, 루트의 자식을 depth 0으로 둔다.
- 컨테이너는 기본으로 접혀 있다.
- 배열 요소의 label은 `[i]`다.
- `Editable.text`는 `pending_text`가 있으면 그것, 없으면 원본 토큰 원문이다. `dirty`는 `pending_text`가 있는지 여부다.
- `usages`는 `Editable` 행에서만 `semantic.usages(&Location{file, path})`이고, 나머지 행은 0이다.
- `Macro.preview`
  - 해석된 노드가 스칼라면 토큰 원문이다.
  - 객체면 `"{…} N개"`, 배열이면 `"[…] N개"`다.
  - 해석에 실패하면 `target=None`이고 `error`에 `ResolveError`를 문자열로 넣는다.
- `"$ref"` 멤버는 자식 없이 `RefSource` 행 하나로 보인다.
- 펼친 객체에 `$ref`가 있으면, 로컬 자식 뒤에 `inherited()`의 항목마다 `Inherited` 행(label = `key`)을 붙인다(depth = 객체 depth + 1).
- `filter`가 비어 있지 않으면 `session.search(q)` 결과 가운데 이 파일 노드와 그 조상만 보인다. 이때 조상은 `state`와 상관없이 펼친 상태로 그린다.
- 파싱에 실패한 파일은 `ParseFailed { message: messages::parse_error(..) }`다.

- [x] **Step 1: 실패하는 테스트**

```rust
#[test] fn number_input_rules() { /* "10"→Ok("10"), " -2.5 "→Ok("-2.5"), "1e5"/"abc"/""/"1."→Err */ }
#[test] fn color_input_rules() { /* "#ff6655"→Ok("ff6655"), "0xA0B0C0"→Ok("A0B0C0"), "FF665"/"GG0000"→Err */ }
#[test] fn hangar_bool_row_is_editable_with_description() {
    // hangar.xc, state에서 "hangar" 펼침 → label "showBuyPremiumButton" 행: Editable{Bool, "true", dirty:false}, description Some
}
#[test] fn pending_edit_marks_row_dirty() { /* set_value(Bool(false)) 후 같은 행 text "false", dirty true */ }
#[test] fn xvm_root_macro_row_previews_target() { /* @xvm.xc "hangar" 행: Macro{target: Some(hangar.xc:hangar), preview 앞부분 "{…}"} */ }
#[test] fn ref_object_shows_ref_source_and_inherited_rows() {
    // battleLabelsTemplates.xc의 `$ref`를 가진 객체 하나를 펼침 → RefSource 행 1개 + Inherited 행 ≥1, 모두 depth 객체+1
    // (구체 경로는 구현 시 fixture에서 골라 고정)
}
#[test] fn parse_failed_file_view() { /* parse_fail_truncated.xc 복사 → ParseFailed, message에 "행"과 UNTOUCHED 포함 */ }
#[test] fn filter_keeps_match_and_ancestors_only() { /* filter "showBuyPremium" → 행 2개(hangar, showBuyPremiumButton) */ }
#[test] fn reveal_expands_ancestors() { /* reveal(a.b.c) 후 is_expanded(a), is_expanded(a.b) */ }
```

- [x] **Step 2: 실패 확인** → **Step 3: 구현** → **Step 4: `cargo test -p xvm-app` PASS**
- [x] **Step 5: 커밋** — `feat(xvm-app): 트리 행 모델과 입력 규칙`

---

### Task 6: 게임 실행 감지 (`game.rs`)

**Files:**
- Create: `crates/xvm-app/src/game.rs`
- Modify: `crates/xvm-app/Cargo.toml` (`sysinfo`)

**Interfaces:**
- Produces:
  - `pub trait ProcessProbe { fn exe_names(&mut self) -> Vec<String>; }`
  - `pub struct SysinfoProbe`(`ProcessProbe` 구현, `sysinfo`로 프로세스 이름을 새로 읽는다)
  - `pub fn game_running(probe: &mut dyn ProcessProbe) -> bool`: ASCII 대소문자를 무시하고 `"WorldOfTanks.exe"`와 같은 이름이 있으면 `true`

- [x] **Step 1: 실패하는 테스트** — 가짜 probe를 쓴다. `["explorer.exe", "worldoftanks.EXE"]` → true, `["WorldOfTanksLauncher.exe"]` → false, 빈 목록 → false.
- [x] **Step 2: 실패 확인** → **Step 3: 구현** → **Step 4: PASS**
- [x] **Step 5: 커밋** — `feat(xvm-app): 게임 실행 감지`

---

### Task 7: 앱 골격 (창, 상태, 사이드바, 상태 표시줄, 배너)

**Files:**
- Create: `crates/xvm-app/src/app_state.rs`, `src/views/sidebar.rs`, `src/views/status.rs`
- Modify: `crates/xvm-app/src/main.rs`

**Interfaces:**
- Consumes: Task 1 API 요약, `env::*`, `messages::*`, `game::*`, `Session`, `list_profiles(&XvmRoot) -> Result<Vec<ProfileInfo { name }>, StoreError>`
- Produces: `pub struct AppState` (GPUI entity). 필드:
  - `session: Option<Session>`, `open_error: Option<String>`, `mode: RunMode`, `paths: AppPaths`
  - `selected_file: Option<String>`, `trees: HashMap<String, TreeState>`, `filter: String`
  - `game_running: bool`, `toast: Option<String>`, `dialog: Option<Dialog>`

  메서드:
  - `select_file(&mut self, name: &str)`
  - `set_value(&mut self, path: &NodePath, v: NewValue)`: 오류는 `toast`에 `messages::session_error`를 넣는다
  - `undo`, `redo`, `open_backup_folder`(`explorer.exe <backups_dir>`)
  - `pub enum Dialog { DiffPreview, SaveResult(String), Conflict, SwitchProfile(String), CloseConfirm }`(Task 9에서 그린다)

- [x] **Step 1: 진입점**
  - `main`은 `AppPaths::from_env` → `init_logging` → `AppConfig::load` → `resolve_root(std::env::args, .., cfg!(debug_assertions))` → `Session::open(XvmRoot::open(root), BackupStore::new(paths.backups_dir))` 순서로 연다.
  - 실패하면 창 하나에 `messages::env_error`/`session_error` 문구와 설정 파일 경로를 보여 준다. 어디에도 쓰지 않는다.
  - 창 제목은 `"XVM Manager — {profile}"`이고, 샌드박스면 뒤에 `" (샌드박스)"`를 붙인다. 기본 폰트는 "Malgun Gothic"이다.

- [x] **Step 2: 레이아웃** — 스펙 §4 그림대로 구성한다.
  - 위: 프로필 선택과 게임 실행 배너. 배너 문구는 `"⚠ 게임 실행 중: 저장하면 게임이 설정을 바로 다시 읽습니다"`다.
  - 왼쪽: 검색창과 파일 목록. 변경된 파일은 이름 뒤에 `●`, 파싱에 실패한 파일은 `⚠`를 붙인다.
  - 가운데: 트리 영역. Task 8 전까지는 빈 자리로 둔다.
  - 아래: `"변경 {n}건"`, [되돌리기 ↶], [다시 실행 ↷](`can_undo`/`can_redo`가 false면 비활성), [변경 내역 보기], [저장](변경이 0이면 비활성), [백업 폴더 열기]

- [x] **Step 3: 주기 작업과 키** — 5초마다 `game_running(&mut SysinfoProbe)`로 배너를 갱신한다. 키 바인딩은 Ctrl+Z 되돌리기, Ctrl+Y 다시 실행, Ctrl+S 변경 내역 보기, Ctrl+F 검색창 포커스다.

- [x] **Step 4: 확인**
  - Run: `cargo build -p xvm-app`, `cargo clippy --workspace --all-targets -- -D warnings` → 성공, 경고 0
  - 실행: Global Constraints의 `XVM_MANAGER_HOME` 방식으로 `cargo run -p xvm-app` → 창 제목에 "(샌드박스)"가 붙고 파일 목록에 46개가 보인다. 스크린샷으로 남긴다.

- [x] **Step 5: 커밋** — `feat(xvm-app): 앱 골격과 사이드바·상태 표시줄`

---

### Task 8: 트리 뷰와 값 편집기

**Files:**
- Create: `crates/xvm-app/src/views/tree_view.rs`, `crates/xvm-app/src/views/editors.rs`
- Modify: `crates/xvm-app/src/app_state.rs`

**Interfaces:**
- Consumes: `tree_model::{rows, Row, RowKind, TreeState, FileView}`, `input_rules::*`, `AppState::set_value`, Task 1 API 요약
- Produces: `AppState::go_to(&mut self, target: &Location)`(파일 선택 → `reveal` → 그 행으로 스크롤)

- [x] **Step 1: 트리 뷰**
  - 가상 리스트로 `rows()` 결과를 그리고, 들여쓰기는 `depth × 16px`다.
  - 트리에는 세로 스크롤바를 붙인다.
  - 컨테이너 행을 클릭하면 `toggle`한다.
  - 파일 머리에 `Descriptions.file`(파일 설명)을 보여 준다.
  - `ParseFailed`면 트리 대신 그 메시지를 보여 주고, 모든 편집을 막는다.

- [x] **Step 2: 편집기**
  - **Bool:** 체크박스를 누르면 바로 `set_value(Bool)`.
  - **Number:** 입력창이다. Enter나 포커스 이탈 때 `parse_number_input`을 거쳐 `set_value(Number)`. 오류면 값을 바꾸지 않고 입력창 아래에 오류 문구를 띄운다.
  - **Text:** 입력창이다. Enter나 포커스 이탈 때 `set_value(Text)`. 표시할 때는 원문 토큰을 풀어 쓴 값을 보여 준다.
  - **Color:** 색 견본과 선택기다. 선택이 끝나면 `normalize_color_input`을 거쳐 `set_value(Color)`. 표시는 원래 표기(`0x`/`#`)를 그대로 쓴다.
  - **조합 중 키는 IME가 먼저 처리한다:** 값 확정은 IME 확정 이후 앱이 받는 Enter·포커스 이탈로만 하고, 조합 중 이벤트로 저장 값이 바뀌지 않게 한다.
  - **변경 표시:** 변경된 행은 label 뒤에 `●`를 붙인다.
  - **영향받는 곳:** `usages > 0`인 Editable 행은 `"영향받는 곳 {n}개"`를 표시한다.

- [x] **Step 3: 읽기 전용 행**
  - **Macro:** `"⤷ {label} = {preview}"`와 [원본으로 이동] 버튼(`go_to(target)`)을 둔다. `error`가 있으면 그 문구를 붉게 보여 준다.
  - **Inherited:** 흐리게 그리고 `"(상속됨 · $ref {source.path})"`를 붙이며 편집기는 없다.
  - **RefSource:** `"$ref → {file:}{path}"`를 흐리게 보여 준다.
  - **Null:** `"null"`을 흐리게 보여 준다.

- [x] **Step 4: 확인**
  - Run: build, clippy → 성공, 경고 0
  - 샌드박스로 실행해 다음을 확인하고 스크린샷으로 남긴다.
    - `hangar.showBuyPremiumButton`을 토글하면 `●`가 붙고 "변경 1건"이 된다.
    - 매크로 행의 [원본으로 이동]이 대상 파일로 이동한다.
    - 가장 큰 파일을 모두 펼쳐 스크롤해 본다.

- [x] **Step 5: 커밋** — `feat(xvm-app): 트리 뷰와 값 편집기`

---

### Task 9: 저장 흐름과 대화상자

**Files:**
- Create: `crates/xvm-app/src/views/dialogs.rs`
- Modify: `crates/xvm-app/src/app_state.rs`

**Interfaces:**
- Consumes: `Session::{diff_preview, save, reload_discarding, switch_profile, pending_count}`, `SaveReport::has_conflict`, `messages::*`, `Dialog`
- Produces: `pub fn close_guard(pending_count: usize) -> CloseDecision`, `pub enum CloseDecision { CloseNow, AskConfirm }`(app_state.rs, 단위 테스트 대상)

- [x] **Step 1: 실패하는 테스트** — `close_guard(0) == CloseNow`, `close_guard(3) == AskConfirm`.
- [x] **Step 2: 실패 확인** → **Step 3: 구현**
  - **변경 내역 보기** (Ctrl+S, [변경 내역 보기]): `diff_preview()`를 파일별로 묶어 `path: old → new`로 보여 준다. 게임이 실행 중이면 맨 위에 배너 문구를 반복한다. 버튼은 [저장]과 [취소]다.
  - **저장:** `save()` → `SaveResult(messages::save_summary + 파일별 messages::save_result)`. `has_conflict()`면 이어서 `Conflict` 대화상자를 띄운다. 버튼은 [다시 불러오기(편집 버림)](→ `reload_discarding`, 트리 상태 초기화)와 [취소]다.
  - **프로필 전환:** 변경이 있으면 바로 `toast(session_error(Dirty))`를 띄우고 선택을 되돌린다. 변경이 없으면 `SwitchProfile(name)` 확인 대화상자를 띄운다. 문구는 `"'{name}' 프로필로 전환합니다. xvm.xc를 바꾸기 전에 백업합니다."`이고, 확인하면 `switch_profile` → 트리와 선택 초기화, 창 제목 갱신. `SwitchedBackupIncomplete`면 전환을 유지하고 경고를 띄운다.
  - **창 닫기:** 닫기 요청을 가로채 `close_guard`가 `AskConfirm`이면 `CloseConfirm` 대화상자를 띄운다. 버튼은 [저장하지 않고 닫기]와 [취소]다.
- [x] **Step 4: 확인**
  - Run: `cargo test -p xvm-app`, build, clippy → 통과
  - 샌드박스로 실행해 다음을 확인한다.
    - **저장:** 편집 후 저장하면 샌드박스 파일만 바뀌고 `backups`에 새 폴더가 생긴다.
    - **충돌:** 편집한 뒤 메모장으로 같은 샌드박스 파일을 고치고 저장하면 충돌 대화상자가 뜬다.
    - **창 닫기:** 변경이 있는 채로 창을 닫으면 확인 대화상자가 뜬다.
- [x] **Step 5: 커밋** — `feat(xvm-app): 저장 흐름과 대화상자`

---

### Task 10: 수동 체크리스트와 사용 안내

**Files:**
- Create: `docs/manual-checklist.md`
- Modify: `README.md`

- [x] **Step 1: `docs/manual-checklist.md` 작성** (한국어, 항목마다 `- [ ]`)
  - Task 1 IME 항목 1~6을 실제 앱의 문자열 편집기에서 다시 확인한다.
  - 색상 선택기로 `0x` 표기 색과 `#` 표기 색을 바꾸고 저장해 원래 표기가 유지되는지 확인한다.
  - 가장 큰 파일의 트리를 모두 펼쳐 스크롤한다.
  - 편집, 되돌리기(Ctrl+Z), 다시 실행(Ctrl+Y), 저장, 백업 폴더 열기를 확인한다.
  - 외부 변경 충돌과 다시 불러오기를 확인한다.
  - 파싱 실패 파일이 읽기 전용으로 열리는지 확인한다(샌드박스 파일 하나를 일부러 자른다).
  - 프로필 전환을 확인한다. 변경이 있을 때 막히는지, 확인한 뒤 전환되는지 본다.
  - 게임 실행 배너를 확인한다. 아무 exe를 `WorldOfTanks.exe`라는 이름으로 복사해 실행한다.
  - 저장하지 않은 채 창을 닫을 때 확인이 뜨는지 본다.
  - 릴리스 빌드가 `config.toml`의 루트를 쓰는지 확인한다. 이 항목은 **사용자가 직접**, 백업을 확인한 뒤 실제 폴더로 한다.

- [x] **Step 2: README에 사용 안내 추가** — 빌드와 실행 방법(`cargo run -p xvm-app`, 샌드박스 기본, `--real`), `config.toml` 형식과 위치, 백업·로그 위치, `XVM_MANAGER_HOME`을 적는다.

- [x] **Step 3: 최종 확인**
  - Run: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` → 통과, 경고 0
  - 실제 폴더 `xvm.xc`의 mtime이 기준값 `2026-10-14 21:19:06.050339900 +0900`과 같은지 확인한다.

- [x] **Step 4: 사람 확인** — 사용자가 체크리스트를 수행하고 결과를 표시한다.

- [x] **Step 5: 커밋** — `docs: 수동 체크리스트와 사용 안내`

---

## 진행 결과와 v1.1 후보

**상태: 완료 (2026-12-13).** 10개 Task를 모두 구현했다. 매 Task를 리뷰했고, Task 8·9는 한 번씩 수정했다. 브랜치 전체 최종 리뷰를 받은 뒤 한 번 더 수정했고, 수동 체크리스트(`docs/manual-checklist.md`) 41개 항목을 사용자가 모두 통과로 확인했다. `cargo test --workspace` 243개가 통과하고 clippy 경고는 0이다. 작업하는 동안 실제 XVM 폴더는 바뀌지 않았다.

**계획과 달라진 점**
- gpui-component를 crates.io 버전이 아니라 `longbridge/gpui-kit`의 커밋 `c21e755`로 고정했다. 이 커밋이 gpui `=0.3.0`(crates.io)을 정확히 지정하기 때문이다.
- Microsoft 한국어 IME는 조합 중 Enter/Esc/Ctrl 키를 받으면 조합을 먼저 확정한 뒤 키를 넘긴다. 그래서 Task 1의 5번 기준을 "글자 손실 없음"으로 바로잡았다.
- 샌드박스 모드의 백업은 `<base>\sandbox\backups`에 둔다. 실제 모드의 `<base>\backups`와 섞이지 않게 하려는 것이다.
- 실제 모드에서는 창 제목에 ` (실제 폴더)`를 붙인다.

**v1.1 후보** (리뷰에서 미뤄 둔 항목)
- 매크로·상속 행의 미리보기가 저장 전 편집값(`pending_text`)을 반영하지 않는다.
- 여러 줄 문자열을 편집할 수 없고, 읽기 전용인 이유도 표시하지 않는다.
- `XVM_MANAGER_HOME`을 실제 XVM 루트 안으로 지정하는 경우를 막지 않는다.
- 상속 행의 꼬리표가 길면 잘리고, 상속 행에 설명이 없다.
- 색상 선택기에서 Esc를 눌러도 고르던 색이 반영된다.
- 같은 색을 대소문자만 바꿔 다시 고르면 변경으로 기록된다.
- 대화상자를 닫기 전에 보류된 값이, 프로필 전환·다시 불러오기 뒤에는 반영되지 않고 버려진다.
- `xvm-store/tests/root_backup.rs`가 rustfmt 형식에 맞지 않는다.
- 백업 복원 UI, `$ref` 상속 키 오버라이드, 매크로를 리터럴로 바꾸기(v1 범위 밖).
