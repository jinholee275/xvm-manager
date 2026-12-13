# XVM Manager v1.2 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 앱 안에서 백업을 골라 미리 보고 복원하고, 값이 정해진 문자열 항목을 드롭다운으로 고르게 하며, 미뤄 둔 다듬기 11건을 고친다.

**Architecture**
- 복원은 저장과 같은 쓰기 경로(`xvm_store::save_file`)를 쓴다.
  - `xvm-store`에 백업 목록 읽기와 manifest `kind`를 덧붙인다.
  - `xvm-session`에 복원 후보 계산과 복원 실행을 덧붙인다.
  - `xvm-app`은 대화상자만 그린다.
- 고를 값은 언어와 무관한 `choices.toml`과 GPUI 없는 조회 모듈(`choices.rs`)로 정한다.
  - 조회 규칙은 설명 카탈로그(`describe.rs`)의 조각 패턴 규칙을 재사용한다.

**Tech Stack**: Rust 2024, gpui `=0.3.0`, gpui-component(`longbridge/gpui-kit` `c21e755`), toml, serde_json, sha2, similar

**Spec:** `docs/superpowers/specs/2026-12-13-xvm-manager-v1-2-design.md`

## Global Constraints

- **실제 폴더 쓰기 금지:** 실제 XVM 폴더(`C:\Games\World_of_Tanks_ASIA\res_mods\configs\xvm`)는 개발과 자동 테스트에서 절대 수정하지 않는다.
  - 앱 실행은 디버그 빌드 샌드박스와 `XVM_MANAGER_HOME=target/xvm-home-<task>`로만 한다. `--real`과 release 빌드는 쓰지 않는다.
  - `%APPDATA%\XvmManager`에도 쓰지 않는다.
- **쓰는 계층:** 실제 XVM 폴더(와 샌드박스 사본의 편집·복원 저장)에 쓰는 계층은 `xvm-store`뿐이다.
- **덧붙이기만:** 코어 크레이트(`xc-core`, `xvm-store`, `xvm-session`)는 덧붙이기만 한다. 기존 Display 문구와 동작은 바꾸지 않는다. 오류 값의 구조화(페이로드를 Display가 같은 타입으로 바꾸기)는 허용한다.
- **오류 처리:** 테스트 밖에서 `unwrap`과 `expect`를 쓰지 않는다.
- **사용자 문구**
  - 새 사용자 문구는 `crates/xvm-app/locales/{ko,en,ru,ja,zh-CN}/ui.toml`에 같은 키로 넣는다. 코드에 직접 쓰지 않는다.
  - 실패 알림의 `untouched` 문장은 변형으로 정하고 정확히 한 번 나온다.
- **복원 대상:** `.xc`와 `xvm.xc`뿐이다. `py_macro/`의 `.py`는 다루지 않는다. 지금 없는 파일은 만들지 않는다.
- **보존 개수:** 최근 50개와 `initial`이다. 바꾸지 않는다.
- **확인 명령:** `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`
- **커밋:** 접두사는 영어, 설명과 본문은 한국어다. 각 Task가 끝나면 이 계획서의 해당 체크박스를 그 Task 커밋에서 체크한다.

## Review Focus

1. **미리보기와 복원 사이에 파일이 바뀐 경우**
   - 시나리오: 미리보기를 연 뒤 게임이나 다른 편집기가 그 파일을 바꿨다.
   - 기대: `Conflict`로 그 파일만 거절한다. 나머지는 복원한다. 거절한 파일은 바이트가 그대로다.
   - 테스트: Task 2의 `restore_conflict_after_preview_leaves_file`
2. **목록에 없는 값이 이미 들어 있는 드롭다운 항목**
   - 시나리오: `align: "middle"`처럼 목록에 없는 값이 이미 들어 있다.
   - 기대: "(목록에 없음)"으로 그대로 보이고, 저장해도 바이트가 바뀌지 않는다.
   - 테스트: Task 5의 `choice_items_keep_unknown_current_value_first`
3. **손상된 백업**
   - 시나리오: manifest가 깨진 백업 폴더, 또는 sha256이 맞지 않는 백업 파일이 있다.
   - 기대: 목록 전체는 열리고, 그 폴더나 파일만 고를 수 없다.
   - 테스트: Task 1의 `list_marks_broken_manifest_without_failing`, `read_entry_rejects_hash_mismatch`
4. **복원 대상에 `xvm.xc`가 있고, 가리키는 프로필이 지금 루트에 없는 경우**
   - 기대: `xvm.xc`만 고를 수 없고, 다른 파일은 고를 수 있다.
   - 테스트: Task 2의 `restore_xvm_xc_to_missing_profile_is_blocked`
5. **저장하지 않은 편집과 보류 입력이 있는 상태에서 복원, 프로필 전환, 다시 불러오기를 하는 경우**
   - 기대: 편집과 입력이 말없이 사라지지 않는다. 보류 입력은 먼저 확정되고 "저장하지 않은 변경" 확인에 들어간다.
   - 테스트: Task 3의 `pending_input_committed_before_profile_switch`, Task 6의 `open_restore_refused_while_dirty`

## 파일 구조

| 파일 | 하는 일 | Task |
|---|---|---|
| `crates/xvm-store/src/profile.rs`, `error.rs` | `BootFileProblem`으로 `BadBootFile` 구조화 | 3 |
| `crates/xvm-store/src/backup.rs` | `BackupKind`, `BackupInfo`, `list`, `read_entry`, `begin_with_kind` | 1 |
| `crates/xvm-store/tests/backup_list.rs` | 목록·읽기·kind 테스트 | 1 |
| `crates/xvm-session/src/restore.rs` (새 파일) | 복원 후보 계산과 실행 | 2 |
| `crates/xvm-session/tests/restoring.rs` | 복원 테스트 | 2 |
| `crates/xvm-app/src/env.rs`, `main.rs` | base 위치 검사(다듬기 1) | 3 |
| `crates/xvm-app/src/messages.rs`, `locales/*/ui.toml` | 새 문구, `BadBootFile`·`save_not_loaded` | 3, 4, 6 |
| `crates/xvm-app/src/app_state.rs` | 보류 입력 확정, 복원 대화상자 상태 | 3, 4, 6 |
| `crates/xvm-app/src/tree_model.rs`, `row_text.rs` | 미리보기의 편집값, 여러 줄 첫 줄, 파일 색인 | 4 |
| `crates/xvm-app/src/views/editors.rs` | 색상 선택기 Esc·대소문자, 드롭다운 | 4, 5 |
| `crates/xvm-app/locales/choices.toml`, `src/choices.rs` (새 파일) | 고를 값 데이터와 조회 | 5 |
| `crates/xvm-app/src/views/dialogs.rs`, `views/status.rs`, `views/mod.rs` | 복원 대화상자, [백업 복원] 버튼, 오류 화면 [설정] | 4, 6 |
| `AGENTS.md`, `README.md`, `docs/manual-checklist.md` | 확인 명령, 사용 안내, 수동 체크리스트 | 3, 7 |

---

### Task 1: 백업 목록과 읽기(`xvm-store`)

**Files:**
- Modify: `crates/xvm-store/src/backup.rs`, `crates/xvm-store/src/lib.rs`(다시 내보내기)
- Test: `crates/xvm-store/tests/backup_list.rs`

**Interfaces:**
- Produces
  - 복원 백업은 manifest에 `"kind": "restore"`와 `"source": "<폴더 이름>"`을 쓴다. 저장 백업은 지금처럼 `kind`를 쓰지 않는다. 그래서 기존 manifest 바이트 형식이 그대로다.
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum BackupKind { Initial, Save, Restore { source: String } }

  #[derive(Debug, Clone)]
  pub struct BackupEntry { pub rel: String, pub sha256: String }

  #[derive(Debug, Clone)]
  pub struct BackupInfo {
      pub name: String,                 // "initial" 또는 타임스탬프 폴더 이름
      pub kind: BackupKind,
      pub created: Option<String>,      // manifest의 created(RFC 3339)
      pub root: Option<String>,         // manifest의 root
      pub entries: Vec<BackupEntry>,
      pub error: Option<String>,        // manifest가 없거나 읽지 못한 이유(영어 로그용)
  }

  impl BackupStore {
      /// 최신 타임스탬프 폴더부터, 맨 끝에 initial. 폴더 하나의 실패는 그 항목의 error로만 남긴다.
      /// 백업 폴더가 아직 없으면 빈 목록이다.
      pub fn list(&self) -> Result<Vec<BackupInfo>, StoreError>;
      /// rel은 validate_rel로 검사한다. 읽은 바이트의 sha256이 manifest와 다르면 BackupCorrupt다.
      pub fn read_entry(&self, info: &BackupInfo, rel: &str) -> Result<Vec<u8>, StoreError>;
      pub fn begin_with_kind(&self, root: &XvmRoot, kind: BackupKind) -> Result<BackupSession, StoreError>;
  }
  // StoreError에 덧붙인다.
  #[error("백업 파일이 손상되었습니다: {0}")] BackupCorrupt(String),
  ```
- `begin(root)`는 `begin_with_kind(root, BackupKind::Save)`와 같다.

- [x] **Step 1: 실패하는 테스트를 쓴다**(TempDir 루트와 TempDir 백업 폴더만 쓴다)
  - `list_orders_newest_first_initial_last`: `ensure_initial_snapshot`을 한 뒤 저장 세션 두 개를 `finish`한다. 이름이 `[두번째, 첫번째, "initial"]` 순서이고, kind가 `Save, Save, Initial`이다.
  - `list_marks_broken_manifest_without_failing`: 타임스탬프 폴더 하나의 `manifest.json`을 `"{"`로 덮는다. `list()`는 `Ok`이고, 그 항목만 `error.is_some()`이며 `entries`가 비어 있다.
  - `list_reads_restore_kind_and_source`: `begin_with_kind(.., Restore { source: "20261213-010203-000".into() })`로 기록하고 `finish`한다. 목록의 kind가 같다.
  - `save_manifest_has_no_kind_field`: 저장 세션 manifest 텍스트에 `"kind"`가 없다.
  - `read_entry_returns_backup_bytes`: BOM+CRLF 바이트를 record하면 같은 바이트가 돌아온다.
  - `read_entry_rejects_hash_mismatch`: 백업 파일을 바꾸면 `Err(StoreError::BackupCorrupt(_))`다.
  - `read_entry_rejects_escape`: `"../x.xc"`는 `Err(StoreError::OutsideRoot(_))`다.
  - `list_on_missing_dir_is_empty`
- [x] **Step 2:** `cargo test -p xvm-store --test backup_list`가 컴파일 오류로 실패하는지 확인한다.
- [x] **Step 3:** 위 시그니처를 구현한다.
  - manifest 읽기는 `serde_json`과 `#[derive(Deserialize)]`이고, `kind`와 `source`는 `Option`이다.
  - 정렬은 폴더 이름의 내림차순이다. 이름이 UTC 타임스탬프라 시간순과 같다.
  - `is_timestamp_dir`이 아닌 폴더는 건너뛴다(`initial.tmp` 등).
- [x] **Step 4:** `cargo test -p xvm-store`가 모두 통과한다.
- [x] **Step 5:** 커밋한다. `feat(xvm-store): 백업 목록 읽기와 복원 백업 종류`

### Task 2: 복원 후보와 복원 실행(`xvm-session`)

**Files:**
- Create: `crates/xvm-session/src/restore.rs`
- Modify: `crates/xvm-session/src/lib.rs`
- Test: `crates/xvm-session/tests/restoring.rs`(기존 `tests/common`의 fixture 복사 헬퍼를 쓴다)

**Interfaces:**
- Consumes: Task 1의 `BackupInfo`, `BackupKind`, `read_entry`, `begin_with_kind`
- Produces:
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum RestoreState {
      Changed,
      Same,
      Missing,              // 지금 루트에 파일이 없다
      Corrupt,              // read_entry 실패
      Unsupported,          // .xc가 아니다(py_macro 등)
      OtherRoot,            // manifest root가 지금 루트와 다르다(정규화, 대소문자 무시)
      ProfileBlocked(String), // xvm.xc: 가리키는 프로필이 없거나 해석할 수 없다. 값은 영어 로그용 이유
  }

  #[derive(Debug, Clone)]
  pub struct RestoreCandidate {
      pub rel: String,
      pub state: RestoreState,
      pub backup_bytes: Option<Vec<u8>>,
      pub current_bytes: Option<Vec<u8>>,
      pub current_fp: Option<xvm_store::Fingerprint>, // 미리보기 때 읽은 지문
      pub profile_change: Option<String>,             // xvm.xc가 다른 프로필을 가리키면 그 이름
  }
  impl RestoreCandidate { pub fn selectable(&self) -> bool; } // Changed일 때만 true

  #[derive(Debug)]
  pub struct RestoreReport {
      pub results: Vec<(String, crate::FileSaveResult)>,
      pub backup_error_source: Option<xvm_store::StoreError>,
      pub reloaded: Result<(), crate::SessionError>,
  }

  impl Session {
      pub fn backup_list(&self) -> Result<Vec<BackupInfo>, SessionError>;
      pub fn restore_candidates(&self, info: &BackupInfo) -> Vec<RestoreCandidate>;
      /// pending이 있으면 Err(SessionError::Dirty). 각 후보를 current_fp를 expected로 save_file한다.
      /// 백업 세션은 하나이고 kind는 Restore { source: info.name }이다. 끝나면 reload_discarding을 한다.
      pub fn restore(&mut self, info: &BackupInfo, picks: &[RestoreCandidate]) -> Result<RestoreReport, SessionError>;
  }
  ```
- 실패 결과의 `message`와 `original_untouched`는 `save`와 같은 규칙이다. 실패 문구는 `SaveFailReason`으로 정해지고 앱이 번역한다.
- `xvm.xc` 판단은 `xvm_store::active_profile(백업 텍스트)`로 하고, 그 이름이 `list_profiles(root)`에 있어야 한다.
- 복원 뒤 `reload_discarding`은 디스크의 `xvm.xc`를 따르므로, 프로필이 바뀌면 새 프로필로 열린다.

- [x] **Step 1: 실패하는 테스트를 쓴다**(TempDir에 fixture 루트를 복사하고, 백업 폴더도 TempDir에 둔다)
  - `candidates_mark_changed_and_same`: 값을 하나 바꿔 저장한다. 최신 백업 후보에서 그 파일이 `Changed`다. `initial` 후보에서 바꾸지 않은 파일은 `Same`이다.
  - `restore_writes_backup_bytes_and_reloads`: 복원 뒤 디스크 바이트가 백업 바이트와 같다. 세션 값도 이전 값이다.
  - `restore_creates_restore_kind_backup_with_pre_restore_bytes`: 복원으로 새 백업이 하나 생긴다. kind는 `Restore { source }`이고, 그 백업의 바이트는 복원 직전 내용이다.
  - `restore_conflict_after_preview_leaves_file`: 후보를 계산한 뒤 파일을 밖에서 바꾼다. 그 파일은 `FileSaveResult::Conflict`이고 바이트는 밖에서 바꾼 그대로다.
  - `restore_refused_while_dirty`: pending이 있으면 `Err(SessionError::Dirty)`이고 디스크는 그대로다.
  - `restore_missing_file_is_not_selectable`: 루트에서 파일을 지운다. `Missing`이고 `selectable()`은 false다.
  - `restore_other_root_is_not_selectable`: manifest root를 다른 경로로 바꾼 백업은 모두 `OtherRoot`다.
  - `restore_xvm_xc_switches_profile`: 루트에 프로필 `alt`를 둔다. `switch_profile("alt")`로 만든 백업의 `xvm.xc` 후보는 `profile_change == Some("default")`다. 복원 뒤 `session.profile() == "default"`다.
  - `restore_xvm_xc_to_missing_profile_is_blocked`: 백업 `xvm.xc`가 가리키는 프로필 폴더를 지운다. `ProfileBlocked(_)`다.
- [x] **Step 2:** `cargo test -p xvm-session --test restoring`이 실패하는지 확인한다.
- [x] **Step 3:** `restore.rs`를 구현한다.
- [x] **Step 4:** `cargo test -p xvm-session`이 모두 통과한다.
- [x] **Step 5:** 커밋한다. `feat(xvm-session): 백업 복원 후보와 복원`

### Task 3: 시작·오류·코어 다듬기(다듬기 1, 4, 7, 8, 10)

**Files:**
- Modify
  - `crates/xvm-app/src/env.rs`, `crates/xvm-app/src/main.rs`, `crates/xvm-app/src/app_state.rs`, `crates/xvm-app/src/messages.rs`
  - `crates/xvm-store/src/error.rs`, `crates/xvm-store/src/profile.rs`, `crates/xvm-session/src/session.rs`(UTF-8 오류 생성 위치), `crates/xvm-session/src/save.rs`(`not_loaded`)
  - `locales/*/ui.toml`, `AGENTS.md`, `crates/xvm-store/tests/root_backup.rs`(rustfmt만)
- Test
  - `crates/xvm-app/src/env.rs`의 tests
  - `crates/xvm-app/tests/messages_i18n.rs`, `crates/xvm-app/tests/app_state.rs`, `crates/xvm-store/tests/profile.rs`

**Interfaces:**
- Produces:
  ```rust
  // xvm-app env.rs
  #[error("App data folder is inside the XVM folder: {base} (XVM root: {root})")]
  EnvError::BaseInsideRoot { base: PathBuf, root: PathBuf },
  /// base가 root 안(root 자신 포함)이면 BaseInsideRoot. 정규화 규칙은 xvm-store의 check_outside와 같다
  /// (없는 부분은 가장 가까운 존재하는 상위 폴더를 canonicalize하고 나머지를 어휘적으로 붙인다).
  pub fn check_base_outside_root(base: &Path, root: &Path) -> Result<(), EnvError>;

  // xvm-store error.rs: BadBootFile의 페이로드를 구조화한다. Display는 지금 문구와 글자 하나까지 같다.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum BootFileProblem {
      NotUtf8, Lex(String), Macro(String), NoString, Unclosed,
      NotProfilePath(String), SwitchCheck(String),
  }
  impl std::fmt::Display for BootFileProblem { /* 지금의 한국어 문구 그대로 */ }
  #[error("xvm.xc를 해석할 수 없습니다: {0}")] BadBootFile(BootFileProblem),
  ```
- `main.rs`의 순서
  1. `AppPaths::from_env`
  2. `AppConfig::load`(읽기만 한다)
  3. `check_base_outside_root(paths.base, config.root)`
  4. 실패하면 `init_logging`을 하지 않고 `AppState::failed`
  5. 성공하면 지금처럼 진행한다.
  - 설정을 읽지 못하면 `DEFAULT_ROOT`로 검사한다.
- `AppState`에 `prefs_writable: bool`을 둔다. `BaseInsideRoot`와 `BadConfig`면 false다. 이때 `set_language`와 `set_theme`는 `save_prefs`를 부르지 않고, 기존 `prefs_save_failed` 문구("이번 실행에만")로 알린다.
- 다듬기 4(보류 입력 확정)
  - `request_profile_switch(name, snapshot: EditorSnapshot)`과 `reload_after_conflict(snapshot)`이 `gate_request(GateRequest::OpenDialog, snapshot)`을 먼저 거치게 한다.
  - 확정은 기존 `commit_before_dialog` 흐름으로 한다. 뷰는 대화상자를 열 때와 같은 방식으로 스냅샷을 넘긴다.
- 새 ui 키(5개 언어)
  - `env_base_inside_root = "앱 데이터 폴더가 XVM 폴더 안에 있어 시작하지 않았습니다: {base}. XVM_MANAGER_HOME을 XVM 폴더 밖으로 지정하세요."`
  - `boot_not_utf8`, `boot_lex`, `boot_macro`, `boot_no_string`, `boot_unclosed`, `boot_not_profile_path`, `boot_switch_check`. 원문 상세는 `{detail}`로 받는다.
- 다듬기 8: `save_not_loaded`의 5개 언어 문구에서 `{file}`을 뺀다. 파일 이름은 앞머리에만 남긴다.

- [x] **Step 1: 실패하는 테스트를 쓴다**
  - `base_inside_root_is_rejected`: `root=T/xvm`, `base=T/xvm/sub`(없는 경로)면 `Err(BaseInsideRoot)`다.
  - `base_equal_root_is_rejected`
  - `base_outside_root_is_ok`: `base=T/home`이면 `Ok`다.
  - `boot_file_problem_display_unchanged`: 일곱 변형마다 `StoreError::BadBootFile(p).to_string()`이 이전 문구와 같다. 이전 문구는 지금 코드의 리터럴을 옮겨 적는다.
  - `boot_file_problem_localized_in_every_language`: 다섯 언어 모두 한글 음절(가-힣)이 ko에서만 나온다. `{detail}`은 원문 그대로 들어간다.
  - `save_not_loaded_names_file_once`: 다섯 언어에서 파일 이름이 정확히 한 번 나온다.
  - `prefs_not_written_when_base_inside_root`: `failed(BaseInsideRoot..)` 상태에서 `set_language(En)` 뒤 config 파일이 생기지 않고, 토스트가 있다.
  - `pending_input_committed_before_profile_switch`: 보류 입력이 있는 스냅샷으로 전환을 요청하면, 값이 먼저 기록되어 `pending_count()==1`이다. 전환 대화상자 대신 Dirty 알림이 뜬다.
  - `pending_input_committed_before_reload`
- [x] **Step 2:** 테스트가 실패하는지 확인한다.
- [x] **Step 3:** 구현한다. `root_backup.rs`는 `cargo fmt`만 한다. AGENTS.md 확인 명령에 `cargo fmt --all -- --check`를 더한다.
- [x] **Step 4:** 세 확인 명령이 모두 통과한다.
- [x] **Step 5:** 커밋한다. `fix: 시작 위치 검사·xvm.xc 오류 다국어화·보류 입력 확정`

### Task 4: 화면 다듬기(다듬기 2, 3, 5, 6, 9, 11)

**Files:**
- Modify: `crates/xvm-app/src/views/editors.rs`, `crates/xvm-app/src/tree_model.rs`, `crates/xvm-app/src/row_text.rs`, `crates/xvm-app/src/views/mod.rs`(오류 화면)
- Test: `crates/xvm-app/tests/row_text.rs`, `crates/xvm-app/tests/tree_model.rs`, `crates/xvm-app/tests/commit_rules.rs`

**Interfaces:**
- Produces
  - `row_text::multiline_first_line(token: &str) -> String`
    - 따옴표를 빼고 첫 번째 비지 않은 줄을 돌려준다.
    - 줄이 더 있으면 끝에 `…`를 붙인다.
  - `row_text::same_color(a: &str, b: &str) -> bool`
    - 두 표시값이 같은 RGB면 true다. `#`/`0x`와 대소문자는 무시한다.
- 다듬기 2: 색상 선택기 팝업에서 Esc를 누르면 `pending` 색을 버리고 commit하지 않는다. 바깥을 클릭해 닫는 것은 지금처럼 확정이다.
- 다듬기 3: `commit_color`는 `same_color(현재 표시값, 새 값)`이면 아무것도 기록하지 않는다.
- 다듬기 5
  - `tree_model`의 `preview()`와 `inherited_preview()`는 원본 위치에 `session.pending_text(file, path)`가 있으면 그 값을 표시값으로 쓴다.
  - 행 설명 캐시(`FileHelp`)는 미리보기를 담지 않으므로 무효화를 바꾸지 않는다.
- 다듬기 6: 오류 화면(`open_error`)에 [설정] 버튼을 둔다. 같은 `Dialog::Settings`를 연다.
- 다듬기 11: 상속 행 description 조회는 `session.files()`에서 이름→`LoadedFile` 맵을 `Builder` 생성 때 한 번 만들어 쓴다.

- [x] **Step 1: 실패하는 테스트를 쓴다**
  - `multiline_first_line_skips_quote_only_line`: `"\"\r\n  first\r\n  second\""` → `"first…"`
  - `multiline_first_line_single`: `"\"a\nb\""` → `"a…"`, `"\"only\""` → `"only"`
  - `same_color_ignores_prefix_and_case`: `("#ff00AA", "0xFF00aa")`면 true이고, `("#ff00aa", "#ff00ab")`면 false다.
  - `color_same_value_case_change_records_nothing`: commit_rules 수준에서 `pending_count`가 0으로 남는다.
  - `inherited_preview_uses_pending_source_value`: 원본 위치를 편집하면 상속 행 preview가 새 값이다.
  - `macro_preview_uses_pending_value`
- [x] **Step 2:** 실패를 확인한다.
- [x] **Step 3:** 구현한다.
- [x] **Step 4:** 확인 명령을 돌린다. 샌드박스(`XVM_MANAGER_HOME=target/xvm-home-t4`)로 띄워 다음 스크린샷을 남기고 앱을 종료한다.
  - 색상 Esc 전후
  - 오류 화면의 [설정]: `XVM_MANAGER_HOME`을 일부러 깨진 config로 만든 scratch 폴더에서 띄운다.
  - 파일 이름: `target/task-4-*.png`
- [x] **Step 5:** 커밋한다. `fix(xvm-app): 색상 선택기·미리보기·여러 줄 표시 다듬기`

### Task 5: 고를 값 드롭다운

**Files:**
- Create: `crates/xvm-app/locales/choices.toml`, `crates/xvm-app/src/choices.rs`
- Modify: `crates/xvm-app/src/lib.rs`, `crates/xvm-app/src/tree_model.rs`(Row에 choices), `crates/xvm-app/src/views/editors.rs`, `crates/xvm-app/src/describe.rs`(패턴 매칭 함수를 `pub(crate)`로 공유), `locales/*/ui.toml`
- Test: `crates/xvm-app/tests/choices.rs`

**Interfaces:**
- Produces:
  ```rust
  pub struct Choices { /* from_toml 결과 */ }
  impl Choices {
      pub fn builtin() -> &'static Choices;              // include_str!("../locales/choices.toml"), OnceLock
      pub fn lookup(&self, file: &str, path: &NodePath) -> Option<&'static [String]>;
  }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct ChoiceItem { pub value: String, pub unknown: bool }
  /// 현재 표시값이 목록에 없으면 맨 앞에 unknown=true로 둔다.
  pub fn choice_items(values: &[String], current: &str) -> Vec<ChoiceItem>;
  // tree_model::Row에 덧붙인다.
  pub choices: Option<&'static [String]>,
  ```
- `Row.choices`의 조건
  - Editable 행
  - 값 종류가 문자열
  - 매크로가 아님
  - `lookup`이 `Some`일 때만 채운다.
- 드롭다운 동작
  - 고르면 `set_value(path, NewValue::Text(v))`를 부른다. 같은 값이면 부르지 않는다.
  - 드롭다운은 입력창과 같은 폭(`EDITOR_WIDTH`)이다.
- 새 ui 키: `choice_not_in_list = "(목록에 없음)"`. 5개 언어에 넣는다.
- `choices.toml`의 처음 내용
  - `[keys]`에는 `align = ["left","center","right"]`, `valign = ["top","center","bottom"]`을 둔다.
  - 그 밖에 default fixture 주석에 문자열 값 목록이 적힌 항목을 `[[file]]` 패턴으로 넣는다.
  - 넣는 항목마다 근거 주석(fixture 파일과 줄)을 toml 주석으로 남긴다.

- [x] **Step 1: 실패하는 테스트를 쓴다**
  - `align_and_valign_have_choices`
  - `file_pattern_beats_key_rule`: 같은 행에 둘 다 맞으면 파일 패턴이 이긴다.
  - `every_choice_pattern_hits_string_row_in_fixture`: 모든 `[[file]]` 패턴과 `[keys]`가 default fixture의 문자열 값 Editable 행에 하나 이상 맞는다.
  - `fixture_values_are_in_list_or_reported`: fixture에서 목록이 붙는 모든 행의 현재 값이 목록 안에 있다. 없으면 실패 메시지에 파일, 경로, 값을 낸다.
  - `choice_items_keep_unknown_current_value_first`: `values=[left,center,right]`, `current="middle"`이면 `[middle(unknown), left, center, right]`다.
  - `choice_items_known_value_not_duplicated`
  - `macro_value_has_no_choices`
- [x] **Step 2:** 실패를 확인한다.
- [x] **Step 3:** 구현한다.
- [x] **Step 4:** 확인 명령을 돌린다. 샌드박스(`target/xvm-home-t5`)에서 `align` 드롭다운이 열린 화면을 `target/task-5-*.png`로 라이트와 다크 각각 남기고 앱을 종료한다.
- [x] **Step 5:** 커밋한다. `feat(xvm-app): 고를 값 드롭다운`

### Task 6: 백업 복원 대화상자

**Files:**
- Modify: `crates/xvm-app/src/app_state.rs`, `crates/xvm-app/src/views/dialogs.rs`, `crates/xvm-app/src/views/status.rs`(버튼), `crates/xvm-app/src/messages.rs`, `locales/*/ui.toml`
- Test: `crates/xvm-app/tests/app_state.rs`

**Interfaces:**
- Consumes: Task 2의 `Session::backup_list`, `restore_candidates`, `restore`, `RestoreCandidate`, `RestoreState`, `RestoreReport`
- Produces:
  ```rust
  Dialog::Restore  // 상태는 AppState.restore: Option<RestoreView>
  pub struct RestoreView {
      pub backups: Vec<BackupInfo>,
      pub selected: Option<usize>,
      pub candidates: Vec<RestoreCandidate>,
      pub checked: BTreeSet<String>,   // rel
      pub focused: Option<String>,     // 미리보기 대상 rel
  }
  impl AppState {
      pub fn open_restore(&mut self, snapshot: EditorSnapshot); // gate를 거친다. pending이 있으면 Dirty 알림만 띄우고 열지 않는다
      pub fn select_backup(&mut self, index: usize);           // 후보를 계산하고, selectable인 것을 checked에 넣는다
      pub fn toggle_restore_file(&mut self, rel: &str);         // selectable만 토글한다
      pub fn focus_restore_file(&mut self, rel: &str);
      pub fn restore_preview_lines(&self) -> Vec<String>;      // 현재→백업 diff. "변경 내역 보기"와 같은 형식이고 앞 200줄 + "n줄 더"
      pub fn backup_label(&self, info: &BackupInfo) -> String; // "12-13 15:42 · default · 3개", 복원 전/첫 실행 상태 표지
      pub fn restore_profile_notice(&self) -> Option<String>;  // checked에 profile_change가 있으면 "프로필이 {name}(으)로 바뀝니다"
      pub fn confirm_restore(&mut self);                       // restore 실행 → 결과 알림 → refresh_after_profile_change
  }
  ```
- 시각 표시
  - 폴더 이름(UTC)을 로컬 시각 `MM-DD HH:MM`으로 바꾼다. `initial`은 `restore_initial_label`로 표시한다.
  - 프로필 표시 규칙: 경로 첫 조각을 쓴다. `xvm.xc`만 있으면 `restore_profile_common`이고, 여러 프로필이면 `restore_profile_mixed`다.
- 결과 알림
  - 성공 n개, 실패 m개를 보인다.
  - 실패 문구는 기존 `messages::save_result`와 같은 경로로 만든다(`untouched` 규칙 포함).
- 새 ui 키(5개 언어)
  - `button_restore`, `restore_title`, `restore_initial_label`, `restore_pre_restore_tag`
  - `restore_profile_common`, `restore_profile_mixed`, `restore_files_count`
  - 상태 7개: `restore_state_changed`, `restore_state_same`, `restore_state_missing`, `restore_state_corrupt`, `restore_state_unsupported`, `restore_state_other_root`, `restore_state_profile_blocked`
  - `restore_profile_notice`, `restore_confirm_button`(`{n}`), `restore_result`(`{ok}`, `{failed}`), `restore_more_lines`(`{n}`), `restore_backup_unreadable`

- [x] **Step 1: 실패하는 테스트를 쓴다**(TempDir 샌드박스 AppState)
  - `open_restore_refused_while_dirty`: pending이 있으면 대화상자가 열리지 않고 토스트가 뜬다.
  - `select_backup_checks_only_selectable`
  - `toggle_ignores_unselectable`
  - `confirm_restore_restores_and_reloads`: 복원 뒤 `current_display`가 백업 값이고, 대화상자가 닫힌다.
  - `confirm_restore_reports_conflict_with_untouched_once`: 후보 계산 뒤 밖에서 파일을 바꾸면 결과 토스트에 `untouched` 문장이 정확히 한 번 나온다.
  - `restore_profile_notice_when_xvm_xc_changes_profile`
  - `backup_label_marks_restore_and_initial`
  - `preview_lines_truncate_with_more_notice`
- [x] **Step 2:** 실패를 확인한다.
- [x] **Step 3:** 구현한다. 대화상자는 6.1절 스케치를 따르고, 두 칸이다. 왼쪽 목록은 스크롤된다. 다크 테마 카드 배경은 v1.1 설정 대화상자와 같은 토큰을 쓴다.
- [x] **Step 4:** 확인 명령을 돌린다. 샌드박스(`target/xvm-home-t6`)에서 값을 바꿔 두 번 저장한 뒤 복원 대화상자를 연다. 아래 화면을 `target/task-6-*.png`로 남기고, 복원을 실행한 뒤 앱을 종료한다.
  - 목록, 파일 상태, 미리보기, 프로필 변경 안내
  - 라이트·한국어, 다크·영어
- [x] **Step 5:** 커밋한다. `feat(xvm-app): 백업 복원 대화상자`

### Task 7: 수동 체크리스트와 문서

**Files:**
- Modify: `docs/manual-checklist.md`, `README.md`, 이 계획서

- [x] **Step 1:** `docs/manual-checklist.md` 끝에 "## v1.2" 절을 더한다. 항목마다 `- [ ]`를 쓰고, 첫머리에는 샌드박스 안내를 둔다. 적어도 다음을 넣는다.
  - [백업 복원]으로 저장 기록을 고르면 바뀐 파일만 체크되어 있다.
  - 미리보기에 바뀔 줄이 보인다.
  - 복원한 뒤 값이 돌아오고, 목록 맨 위에 "복원 전" 기록이 생긴다.
  - "복원 전" 기록으로 다시 복원하면 복원 직전 값으로 돌아온다.
  - 다른 프로필로 전환한 뒤 그 전환 기록의 `xvm.xc`를 고르면 프로필 변경 안내가 뜬다. 복원하면 프로필이 바뀐다.
  - 미리보기를 연 채 메모장으로 그 파일을 고치고 복원하면 그 파일만 거절되고, 원본 문장이 한 번 나온다.
  - `align`이 드롭다운으로 보이고, 고르면 변경 1건이 되며, 되돌리기가 된다.
  - 색상 선택기에서 Esc를 누르면 값이 그대로다. 같은 색을 대소문자만 바꿔도 변경이 생기지 않는다.
  - 입력창에 값을 치고 확정하지 않은 채 프로필을 바꾸려 하면 "저장하지 않은 변경" 알림이 뜬다.
  - 원본 위치 값을 바꾸면 상속 행 미리보기가 바로 바뀐다.
  - 깨진 `config.toml`로 띄운 오류 화면에서 [설정]으로 언어를 바꿀 수 있다.
  - 앱 데이터 폴더가 XVM 폴더 안에 있으면 시작하지 않고 안내가 뜬다. 시험은 실제 폴더가 아닌 scratch 폴더로 한다.
    - scratch 폴더 `S`에 `xvm.xc` 사본을 둔다.
    - `XVM_MANAGER_HOME=S\home`으로 하고, `S\home\config.toml`에 `root = 'S'`를 적는다.
    - 띄운 뒤 `S\home\logs`가 생기지 않았는지도 확인한다.
- [x] **Step 2:** README에 [백업 복원]과 드롭다운, `choices.toml` 기여 방법을 더한다.
- [x] **Step 3:** **사람 확인.** 사용자가 v1.2 절을 수행하고 결과를 표시한다.
- [x] **Step 4:** 커밋한다. `docs: v1.2 수동 체크리스트와 사용 안내`

## 진행 결과와 v1.3 후보

- 2026-12-13 사용자가 수동 체크리스트 v1.2 절 19개 항목을 모두 통과로 확인했다.
  - 최종 리뷰 판정은 "수정 후 머지"였다. 권고된 수정은 `abaa160`에 반영했다.
  - 테스트 381개가 통과하고 clippy 경고와 fmt 차이는 없다.
- 실행 중 조정자가 내린 판단
  - 복원 후보에 `RestoreState::Unreadable`(지금 파일을 읽을 수 없음)을 덧붙였다.
  - 고를 수 없는 pick은 결과에 `Failed(untouched)`로 남긴다.
  - 복원 뒤 다시 불러오기에 실패하면 앱을 다시 시작할 때까지 저장, 전환, 복원을 막는다.
  - `BadBootFile`의 상세를 `BootFileProblem`과 `SwitchCheckReason`으로 구조화했다. Display는 그대로다.
  - 설정 파일을 읽지 못하면 로그 초기화도 건너뛴다.
  - 마지막 수정은 Codex가 새 hook 확인 화면에서 멈춰 Claude 워커가 맡았다.
- v1.3 후보(이번 범위 밖, 리뷰에서 미룬 것)
  - 고를 수 없는 pick의 실패 문구가 `NotLoaded`("해석하지 못한 파일…")로 나온다.
  - 드롭다운의 deferred 선택이 대화상자에 막혔을 때 표시와 확정 값이 잠깐 어긋난다.
  - `commit_before_dialog`가 Choice 편집기의 deferred를 확정하지 않는다.
  - 오류 화면에서 언어를 바꿔도 본문 오류 문구는 처음 언어로 남는다.
  - "저장해도 바이트가 바뀌지 않는다"(Review Focus 2)를 자동 테스트로 고정한다.
  - 공통 `align`에 Flash `justify` 값을 허용할지 검토한다.
  - 원래 v1.3 범위: 여러 줄 문자열 편집, 매크로를 고정값으로 바꾸기
