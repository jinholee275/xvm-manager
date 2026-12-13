# XVM Manager v1.1 (테마 · 다국어 · 파일 제목 · 층별 항목 설명) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 사용자가 파일과 항목의 역할을 자기 언어로 읽고, 고른 테마로 편집하게 한다.

**Architecture:** GPUI 없는 새 모듈 세 개를 `xvm-app`에 더한다. 그 위에 기존 뷰를 바꾼다.
- `i18n`: 언어별 UI 문구 카탈로그
- `describe`: 층별 설명 조회
- `prefs`: 테마·언어 설정 읽기와 쓰기

문구와 설명은 `crates/xvm-app/locales/<lang>/{ui,xvm}.toml`에 두고 `include_str!`로 넣는다. 코어 크레이트에는 오류 종류를 덧붙이는 변경만 한다.

**Tech Stack:** Rust 2024, gpui 0.3.0, gpui-component(rev `c21e755`), `toml` 1.2.3, 새로 직접 쓰는 의존성 `toml_edit` 0.25.21과 `sys-locale` 0.3.2(둘 다 이미 `Cargo.lock`에 있음).

**Spec:** `docs/superpowers/specs/2026-12-13-xvm-manager-v1-1-design.md` (v1: `docs/superpowers/specs/2026-12-13-xvm-manager-design.md`)

## Global Constraints

- 실제 XVM 폴더 `C:\Games\World_of_Tanks_ASIA\res_mods\configs\xvm`는 개발과 테스트에서 **절대 수정하지 않는다**.
  - 앱은 `--real` 없이 디버그 빌드로만 실행한다.
  - 실행할 때는 `XVM_MANAGER_HOME`을 scratch 폴더로 지정한다.
  - 테스트는 `tempfile::TempDir`를 쓴다.
- `unwrap`/`expect`는 테스트 밖에서 쓰지 않는다(clippy deny).
- 사용자에게 보이는 모든 문구는 카탈로그에서 온다. 코드에 한국어 사용자 문구를 새로 박지 않는다.
- 언어 코드는 `ko`, `en`, `ru`, `ja`, `zh-CN`, 이 다섯 개만 쓴다. 카탈로그 파일 폴더 이름도 같다.
- 누락 문구는 해당 언어 → `en` → `ko` 순서로 대신한다.
- 설정 파일은 `<base>\config.toml`이다. 키는 `theme = "system"|"light"|"dark"`와 `language = "<코드>"`다.
  - 알 수 없는 값은 기본값으로 처리하고 `tracing::warn!`을 남긴다.
  - `root` 키의 기존 규칙(비거나 상대 경로면 BadConfig)은 그대로다.
- "원본 파일은 변경되지 않았습니다"에 해당하는 문장(카탈로그 키 `untouched`)은 실패 메시지에 **정확히 한 번** 들어간다. 판단은 오류 변형으로 하고, 문구를 검색해서 판단하지 않는다.
- 설명의 정확성: 확신이 없는 키에는 설명을 쓰지 않는다. 단위는 근거(`.xc` 주석, XVM 공식 문서)가 있을 때만 적는다.
- 설명 찾는 순서는 다음과 같다. 상속 행은 원본 파일과 원본 경로로 찾는다.
  1. 파일별 경로 패턴(세그먼트 배열, `"*"`는 세그먼트 하나에 맞음, 와일드카드가 적은 쪽 우선, 같으면 먼저 적은 쪽 우선)
  2. 공통 용어집(키 이름)
  3. `.xc` 주석
- 용어집에는 어느 파일에서나 뜻이 같은 키만 넣는다. `format`, `color`는 넣지 않는다.
- 설명이 붙는 비율: default fixture에서 `vehicleNames.xc`를 뺀 값 행(Editable과 Inherited) 중 80% 이상이 1층 또는 2층 설명을 받아야 한다.
- 트리 행 높이는 고정이다(`uniform_list`, `ROW_HEIGHT`).
- 코어 크레이트는 동작을 바꾸지 않는다. 덧붙이는 필드와 열거형만 허용한다.
- 문서와 주석은 한국어로 쓴다. 커밋은 Conventional Commits 형식이다.
- Task가 끝날 때마다 이 계획서의 체크박스를 체크한다.

## Review Focus

1. **주석이 있는 기존 `config.toml`:** `root`와 사용자 주석이 있는 파일에서 테마를 바꿔 저장하면, `root`와 주석이 그대로 남고 두 키만 바뀌어야 한다. → Task 3 `save_keeps_root_and_comments`
2. **`config.toml`의 잘못된 값이나 쓰기 실패:** `language = "de"`나 `theme = "blue"`가 있어도 앱은 기본값으로 열린다. 파일이 읽기 전용이면 알림만 띄우고 현재 세션에는 적용한다. → Task 3 `unknown_values_fall_back`, `save_to_readonly_file_errors_without_panic`
3. **카탈로그에 없는 파일이 있는 프로필:** 다른 사람이 만든 프로필에 `myCustom.xc` 같은 파일이 있으면, 제목은 파일 이름을 쓰고 부제목은 없다. 그 파일의 행 설명은 `.xc` 주석으로 넘어간다. → Task 4 `unknown_file_falls_back`, Task 8 `file_entries_unknown_file_title_is_name`
4. **편집 중 언어 전환:** pending 편집이 있을 때 언어를 바꿔도 편집 건수, undo 기록, 선택 파일이 그대로여야 한다. → Task 7 `set_language_keeps_session_state`
5. **번역된 실패 메시지:** 5개 언어 모두에서 저장 실패, 충돌, 파싱 실패 메시지에 `untouched` 문장이 정확히 한 번 들어 있어야 한다. → Task 2 `untouched_exactly_once_in_every_language`

---

## 파일 구조

| 파일 | 역할 |
|---|---|
| `crates/xvm-app/src/i18n.rs` (새로) | `Lang`, `Catalog`, UI 문구 조회와 형식 채우기, Windows 언어 감지 |
| `crates/xvm-app/locales/<lang>/ui.toml` (새로, 5개) | UI 문구. 평평한 `key = "text"`, 자리표시자 `{name}` |
| `crates/xvm-app/src/describe.rs` (새로) | `xvm.toml` 해석, 층별 설명 조회, 파일 제목·요약, 설명 비율 계산 |
| `crates/xvm-app/locales/<lang>/xvm.toml` (새로, 5개) | 파일 제목·요약, 파일별 경로 설명, 공통 용어집 |
| `crates/xvm-app/src/prefs.rs` (새로) | `ThemePref`, 설정 읽기와 보존 쓰기 |
| `crates/xvm-app/src/messages.rs` | 모든 함수가 `&Catalog`를 받는다. 문구는 카탈로그에서 가져온다 |
| `crates/xvm-app/src/tree_model.rs`, `row_text.rs`, `app_state.rs` | 설명 층, 검색, 제목, 언어 상태 |
| `crates/xvm-app/src/views/*.rs`, `main.rs` | 테마, 설정 대화상자, 사이드바, 행 표시 |
| `crates/xc-core/src/cst.rs`, `lexer.rs` | `ParseError.kind` 덧붙이기 |
| `crates/xvm-session/src/save.rs` | `FileSaveResult::Failed.reason` 덧붙이기 |

---

### Task 1: 언어 카탈로그(`i18n`)와 UI 문구 5개 언어

**Files:**
- Create: `crates/xvm-app/src/i18n.rs`, `crates/xvm-app/locales/{ko,en,ru,ja,zh-CN}/ui.toml`
- Modify: `crates/xvm-app/src/lib.rs`, `crates/xvm-app/Cargo.toml`(`sys-locale = "0.3.2"`)
- Test: `crates/xvm-app/tests/i18n.rs`

**Interfaces:**
- Produces:
  - `pub enum Lang { Ko, En, Ru, Ja, ZhCn }`
  - `Lang::ALL: [Lang; 5]`
  - `Lang::code(self) -> &'static str` (`"zh-CN"` 등)
  - `Lang::from_code(&str) -> Option<Lang>`
  - `Lang::native_name(self) -> &'static str` (`"한국어"`, `"English"`, `"Русский"`, `"日本語"`, `"简体中文"`)
  - `pub fn detect_system_lang(locale: Option<&str>) -> Lang`
    - 접두사 규칙: `ko`→Ko, `ja`→Ja, `ru`→Ru, `zh`→ZhCn, 그 밖과 None→En
    - 호출하는 쪽이 `sys_locale::get_locale()`을 넘긴다.
  - `pub struct Catalog`
    - `Catalog::get(Lang) -> &'static Catalog` (`OnceLock`으로 한 번만 해석)
    - `fn lang(&self) -> Lang`
    - `fn ui(&self, key: &str) -> &str`: 대체 순서 lang→en→ko. 모든 언어에 없으면 key 자체를 돌려주고 `debug_assert!`한다.
    - `fn fmt(&self, key: &str, args: &[(&str, &str)]) -> String`: `{name}`을 바꾼다.
    - `fn ui_keys(&self) -> Vec<&str>` (테스트용)
  - `ui.toml`의 키는 지금 `messages.rs`에 있는 모든 상수와 함수 문구다. 키 이름은 snake_case로 하고, 상수 이름을 소문자로 바꾼 것을 쓴다(예: `button_save`, `untouched`, `game_running_banner`).

- [x] **Step 1: 실패하는 테스트 작성** (`tests/i18n.rs`)
  - `all_languages_have_all_ko_keys`: `Lang::ALL`의 모든 언어에서 `ui_keys()` 집합이 ko의 집합과 같다.
  - `placeholders_match_across_languages`: 각 키의 `{…}` 자리표시자 집합이 ko와 같다.
  - `fallback_order`: 테스트용 `Catalog::from_tables(lang, own, en, ko)` 생성자로 확인한다(이 생성자도 공개). own에 없고 en에 있으면 en 값이 나온다. en에도 없으면 ko 값이 나온다.
  - `detect_system_lang_prefixes`: `Some("ko-KR")`→Ko, `Some("ja-JP")`→Ja, `Some("ru")`→Ru, `Some("zh-TW")`→ZhCn, `Some("de-DE")`→En, `None`→En.
  - `codes_round_trip`: 모든 Lang에서 `from_code(code())`가 자기 자신이다. `from_code("zh-cn")`은 None이다(대소문자를 정확히 맞춤).
  - `untouched_non_empty`: 다섯 언어 모두 `ui("untouched")`가 비어 있지 않다.
- [x] **Step 2:** `cargo test -p xvm-app --test i18n` → 모듈이 없어서 컴파일이 실패한다.
- [x] **Step 3:** `i18n.rs`와 5개 `ui.toml`을 구현한다.
  - ko 문구는 지금 `messages.rs`의 문구를 그대로 옮긴다.
  - en, ru, ja, zh-CN은 번역한다. 러시아어는 XVM 원 주석의 용어를 따른다.
  - `messages.rs`는 아직 바꾸지 않는다(Task 2).
- [x] **Step 4:** `cargo test -p xvm-app --test i18n` → PASS. `cargo clippy --workspace --all-targets -- -D warnings` → 경고 0.
- [x] **Step 5:** 커밋 `feat(xvm-app): 언어 카탈로그와 UI 문구 5개 언어`

### Task 2: 오류 종류 덧붙이기와 메시지 다국어화

**Files:**
- Modify: `crates/xc-core/src/cst.rs`, `crates/xc-core/src/lexer.rs`, `crates/xvm-session/src/save.rs`, `crates/xvm-app/src/messages.rs`, `messages.rs`를 부르는 모든 곳(`app_state.rs`, `views/*.rs`, `main.rs`)
- Test: `crates/xc-core` 단위 테스트, `crates/xvm-app/tests/messages_i18n.rs`, 기존 `messages.rs` 테스트 수정

**Interfaces:**
- Consumes: Task 1의 `Catalog`, `Lang`
- Produces:
  - **xc-core:** `pub enum ParseErrorKind { UnclosedString, UnclosedComment, UnclosedMacro, BadEscape, UnexpectedChar(char), Syntax }`. `ParseError`에 `pub kind: ParseErrorKind` 필드를 더한다.
    - 렉서 오류는 해당 변형으로 바꾼다. 파서의 문자열 메시지는 `Syntax`가 된다.
    - `message` 필드와 `Display`는 그대로 둔다(로그용).
  - **xvm-session:** `pub enum SaveFailReason { NotLoaded, Locked { rel: String }, Io { rel: String, os: String }, Store { detail: String } }`. `FileSaveResult::Failed`에 `reason: SaveFailReason`을 더한다.
    - `message`와 `original_untouched`는 그대로 둔다.
    - `SaveError::Conflict`는 지금처럼 `FileSaveResult::Conflict`로 간다.
  - **xvm-app `messages`:** 모든 공개 함수가 첫 인자로 `cat: &Catalog`를 받는다.
    - 대상 함수: `parse_error`, `save_result`, `save_summary`, `session_error`, `env_error`, `pending_status`, `diff_line`, `switch_profile_prompt`, `close_confirm_body`, `config_file_line`, `backups_folder_missing`, `open_backups_failed`
    - 상수였던 문구는 `cat.ui("…")`로 바꾼다.
    - `UNTOUCHED` 상수와 `with_untouched`의 문구 검색을 없앤다. 각 변형의 분기에서 `untouched` 문장을 붙일지 정한다.
    - 원본이 그대로인 경우: Conflict, VerifyFailed, `Failed{original_untouched:true}`, `StoreError`, 파싱 실패.
  - **`env_error`:** `EnvError` 변형마다 카탈로그 문구를 쓴다. `Io`의 `source`는 원문 그대로 둔다.

- [x] **Step 1: 실패하는 테스트 작성**
  - xc-core:
    - `parse_error_kind_unclosed_string`: `"{\"a\": \"x}"` 파싱 → `kind == UnclosedString`
    - `parse_error_kind_syntax`: `"{\"a\" 1}"` → `Syntax`
  - `tests/messages_i18n.rs`의 `untouched_exactly_once_in_every_language`: `Lang::ALL` × 아래 경우마다 `msg.matches(cat.ui("untouched")).count() == 1`인지 확인한다.
    - `save_result`: Conflict, VerifyFailed, `Failed{reason: Locked, original_untouched: true}`, `Failed{reason: NotLoaded, original_untouched: true}`
    - `parse_error`: kind UnclosedString
    - `session_error(Store(StoreError::UnknownProfile(..)))`
  - `untouched_absent_when_original_changed`: `Failed{reason: Io{..}, original_untouched: false}`면 모든 언어에서 문장 수가 0이다.
  - `english_messages_have_no_hangul`: en 카탈로그로 위 메시지들을 만들면 한글 음절(U+AC00–U+D7A3)이 없다. 단, 파일 이름과 OS 문구 인자는 ASCII로 넣는다.
- [x] **Step 2:** `cargo test --workspace` → 새 테스트가 실패한다.
- [x] **Step 3:** 구현한다.
  - 기존 `messages.rs` 테스트는 `Catalog::get(Lang::Ko)`를 넘기게 고친다. 기대 문구는 바꾸지 않는다. 한국어 문구는 그대로여야 한다.
  - 뷰와 `app_state`는 이 Task에서 `Catalog::get(Lang::Ko)`를 넘긴다. 언어 상태는 Task 7에서 들어온다.
- [x] **Step 4:** `cargo test --workspace` → 전체 PASS. clippy 경고 0.
- [x] **Step 5:** 커밋 `feat: 오류 종류 덧붙이기와 사용자 메시지 다국어화`

### Task 3: 설정(`prefs`) 읽기와 보존 쓰기

**Files:**
- Create: `crates/xvm-app/src/prefs.rs`
- Modify: `crates/xvm-app/src/env.rs`(`AppConfig`에 필드 추가), `crates/xvm-app/Cargo.toml`(`toml_edit = "0.25.21"`), `AGENTS.md`
- Test: `crates/xvm-app/tests/prefs.rs`

**Interfaces:**
- Consumes: `Lang`, `detect_system_lang`
- Produces:
  - `pub enum ThemePref { System, Light, Dark }`, `ThemePref::code() / from_code()` (`"system"|"light"|"dark"`)
  - `AppConfig`에 `pub theme: ThemePref`, `pub language: Option<Lang>`을 더한다. None은 "설정 없음"이다. 호출하는 쪽에서 `detect_system_lang`으로 정한다.
  - 읽기: 기존 `AppConfig` 로더가 두 키를 함께 읽는다.
    - 알 수 없는 값이면 기본값(theme=System, language=None)으로 하고 `warn!`을 남긴다.
    - `root` 규칙은 그대로다.
  - `pub fn save_prefs(config_path: &Path, theme: ThemePref, lang: Lang) -> Result<(), PrefsError>`
    - `toml_edit::DocumentMut`로 읽어 두 키만 바꾸거나 넣는다. 다른 키와 주석은 보존한다.
    - 같은 폴더의 임시 파일에 쓴 뒤 `rename`한다.
    - 파일이 없으면 두 키만 담아 새로 만든다. 부모 폴더가 없으면 만든다.
    - 기존 파일이 TOML로 해석되지 않으면 덮어쓰지 않고 오류를 낸다.
  - `PrefsError`(thiserror): `Io { path, source }`, `Parse { path, message }`. 사용자 문구는 카탈로그 키 `prefs_save_failed`(`{detail}`)다. Task 1의 ui.toml 5개에 이 키를 더한다.

- [x] **Step 1: 실패하는 테스트 작성** (TempDir)
  - `defaults_when_keys_missing`: `root`만 있는 파일 → `theme == System`, `language == None`
  - `reads_valid_values`: `theme = "dark"`, `language = "ja"` → `Dark`, `Some(Ja)`
  - `unknown_values_fall_back`: `theme = "blue"`, `language = "de"` → `System`, `None`. `Ok`로 열린다.
  - `save_keeps_root_and_comments`: 다음 내용의 파일에 `save_prefs(Dark, En)`을 한다.
    ```toml
    # 내 설정
    root = 'D:\x\xvm'  # 경로
    ```
    다시 읽은 문자열에 `# 내 설정`, `# 경로`, `root = 'D:\x\xvm'`이 그대로 있다. 다시 해석하면 `theme == Dark`, `language == Some(En)`이다.
  - `save_creates_missing_file`: 없는 경로 → 생성된다. `root` 키는 없다.
  - `save_refuses_unparseable_file`: 내용이 `root = [`인 파일 → `Err(Parse{..})`, 파일 바이트가 그대로다.
  - `save_to_readonly_file_errors_without_panic`: 읽기 전용 속성 파일 → `Err(Io{..})`, 파일 바이트가 그대로다.
- [x] **Step 2:** `cargo test -p xvm-app --test prefs` → 실패
- [x] **Step 3:** 구현한다. `AGENTS.md` 코드 규칙의 "실제 파일시스템에 쓰는 계층은 `xvm-store`뿐이다."를 다음 문장으로 바꾼다.
  > 실제 XVM 폴더(와 샌드박스 XVM 사본의 편집 저장)에 쓰는 계층은 `xvm-store`뿐이다. 앱 자체 파일(`<base>`의 설정·로그·샌드박스 준비 복사)은 `xvm-app`이 쓴다.
- [x] **Step 4:** 테스트 PASS, clippy 경고 0
- [x] **Step 5:** 커밋 `feat(xvm-app): 테마·언어 설정 읽기와 주석 보존 쓰기`

### Task 4: 층별 설명 조회(`describe`)

**Files:**
- Create: `crates/xvm-app/src/describe.rs`, 시험용 `crates/xvm-app/locales/{ko,en,ru,ja,zh-CN}/xvm.toml`(이 Task에서는 각 파일에 예시 몇 항목만 둔다. 내용은 Task 5·6에서 채운다)
- Test: `crates/xvm-app/tests/describe.rs`

**Interfaces:**
- Consumes: `Lang`, `xc_core::{NodePath, Seg}`, `xc_core::Location`(상속 원본)
- Produces:
  - `xvm.toml` 형식:
    ```toml
    [glossary]
    x = "…"
    alpha = "…"

    [[file]]
    name = "hitLog.xc"
    title = "…"
    summary = "…"

    [[file.entry]]
    path = ["hitLog", "log", "c:dmg-kind"]
    text = "…"
    ```
    - `path`의 각 원소는 키 이름, 배열 첨자의 10진 문자열, 또는 `"*"`다(`"*"`는 키든 첨자든 하나에 맞음).
  - `pub struct Descriptions` 와 `Descriptions::get(Lang) -> &'static Descriptions`
    - 해석에 실패하면 빈 카탈로그를 쓰고 `error!`을 남긴다. 테스트로 실패하지 않음을 보장한다.
    - 언어별 누락 대체: lang에 없는 항목은 en, en에도 없으면 ko 항목을 쓴다. 대체는 항목 단위(file+path, glossary key)로 한다.
  - `pub enum DescSource { FilePath, Glossary }`
  - `pub fn describe(&self, file: &str, path: &NodePath) -> Option<(String, DescSource)>`
    - 1층: `file.entry` 중 맞는 것. 와일드카드 수가 적은 쪽, 같으면 먼저 적은 쪽.
    - 2층: path 마지막 세그먼트가 Key일 때 `glossary[key]`.
    - 3층(`.xc` 주석)은 호출하는 쪽이 붙인다.
    - 파일 이름은 ASCII 대소문자를 무시하고 비교한다.
  - `pub fn file_title(&self, file: &str) -> Option<&str>`, `pub fn file_summary(&self, file: &str) -> Option<&str>`
  - `pub fn patterns(&self) -> impl Iterator<Item = (&str, &[String])>` (테스트 (c)용)
  - `pub struct Coverage { pub described: usize, pub total: usize }`
  - `pub fn coverage(session: &xvm_session::Session, d: &Descriptions) -> Coverage`
    - `vehicleNames.xc`를 뺀 모든 해석된 파일을 모두 펼친다.
    - Editable과 Inherited 행을 센다. Inherited는 원본 위치로 조회한다.
    - 1층이나 2층으로 설명된 행을 `described`로 센다.
    - `tree_model::rows`를 쓰고, 필요하면 `TreeState::expand_all(&mut self, session, file)`를 더한다.

- [x] **Step 1: 실패하는 테스트 작성** (`Descriptions::from_toml(lang_tables…)` 테스트 생성자를 쓴다)
  - `file_path_beats_glossary`: entry `["a","x"]`와 glossary `x`가 함께 있으면, `["a","x"]`는 FilePath로, `["b","x"]`는 Glossary로 찾는다.
  - `fewer_wildcards_win`: `["a","*"]`와 `["a","b"]`가 있으면 `["a","b"]`가 이긴다. 순서를 바꿔 적어도 같다.
  - `same_wildcards_first_listed_wins`
  - `star_matches_index_and_key`: `["list","*","name"]`이 `list[3].name`과 `list.foo.name`에 맞는다.
  - `literal_index_segment`: `["list","0"]`이 `list[0]`에만 맞는다.
  - `keys_with_dots_and_colons`: `["hitLog","log","c:dmg-kind"]`이 맞는다.
  - `glossary_only_for_key_segment`: 마지막 세그먼트가 Index면 2층 조회가 없다.
  - `unknown_file_falls_back`: 카탈로그에 없는 파일 → `file_title` None. 용어집은 여전히 적용된다.
  - `per_entry_language_fallback`: ja에 없는 entry는 en 텍스트로 나온다.
  - `broken_toml_yields_empty_not_panic`
- [x] **Step 2:** 실패 확인
- [x] **Step 3:** 구현한다.
- [x] **Step 4:** PASS, clippy 경고 0
- [x] **Step 5:** 커밋 `feat(xvm-app): 층별 설명 조회`

### Task 5: 설명 내용 — 한국어와 영어

**Files:**
- Modify: `crates/xvm-app/locales/ko/xvm.toml`, `crates/xvm-app/locales/en/xvm.toml`
- Test: `crates/xvm-app/tests/describe_content.rs`

**Interfaces:**
- Consumes: Task 4 전체

- [x] **Step 1: 실패하는 테스트 작성** (default fixture를 TempDir에 복사해 세션을 연다. 기존 테스트의 fixture 헬퍼를 쓴다)
  - `every_pattern_hits_fixture`: ko와 en의 모든 `file.entry` 패턴이 fixture의 실제 경로 하나 이상에 맞는다(설계 테스트 (c)).
  - `every_default_file_has_title_and_summary`: fixture의 46개 파일 모두 ko·en에 `title`과 `summary`가 있다.
  - `coverage_at_least_80_percent`: ko와 en 각각 `described * 100 >= total * 80`. 실패 메시지에 비율과 설명이 없는 상위 경로 20개를 찍는다.
  - `ko_en_same_entries`: ko와 en의 (file, path) 집합과 glossary 키 집합이 같다.
  - `glossary_excludes_context_dependent_keys`: glossary에 `format`, `color`가 없다.
- [x] **Step 2:** 실패 확인. 비율이 기준보다 낮다.
- [x] **Step 3:** 내용을 쓴다.
  - **근거:** fixture `.xc`의 영어·러시아어 주석과 공개 XVM 문서. 확신이 없는 키는 쓰지 않는다.
  - **용어집:** 40~60개 키. fixture에서 자주 나오는 키 중 뜻이 보편적인 것만 넣는다.
  - **파일:** 46개 파일 모두 제목과 요약 1~2문장을 쓴다. 제목은 게임 화면 이름(예: `hitLog.xc` → "피격 로그" / "Hit log")이다.
  - **분량:** 문장은 한 줄 안에 들어가게 짧게(대략 40자 / 80 chars 이내) 쓴다.
- [x] **Step 4:** PASS. 마지막 비율을 보고서에 적는다.
- [x] **Step 5:** 커밋 `feat(xvm-app): 파일 제목과 항목 설명(한국어·영어)`

### Task 6: 설명 내용 — 러시아어·일본어·중국어

**Files:**
- Modify: `crates/xvm-app/locales/{ru,ja,zh-CN}/xvm.toml`
- Test: `crates/xvm-app/tests/describe_content.rs`에 추가

- [x] **Step 1: 실패하는 테스트 작성**
  - `all_languages_same_entries_as_ko`: 다섯 언어 모두 (file, path) 집합, glossary 키, title/summary가 있는 파일 집합이 ko와 같다.
  - `coverage_at_least_80_percent`를 `Lang::ALL`로 넓힌다.
  - `every_pattern_hits_fixture`를 `Lang::ALL`로 넓힌다.
- [x] **Step 2:** 실패 확인
- [x] **Step 3:** en을 원문으로 번역한다. 러시아어는 fixture의 러시아어 주석 용어를 우선한다. 게임 화면 용어는 각 언어 WoT 클라이언트의 통용 용어를 쓴다.
- [x] **Step 4:** PASS
- [x] **Step 5:** 커밋 `feat(xvm-app): 항목 설명 러시아어·일본어·중국어`

### Task 7: 테마·언어 적용과 설정 대화상자

**Files:**
- Modify: `crates/xvm-app/src/app_state.rs`, `crates/xvm-app/src/main.rs`, `crates/xvm-app/src/views/{mod,dialogs,status}.rs`, `ui.toml` 5개(새 키)
- Test: `crates/xvm-app/tests/app_state.rs`

**Interfaces:**
- Consumes: `Catalog`, `Lang`, `ThemePref`, `save_prefs`, `AppConfig.theme/language`
- Produces:
  - `AppState`에 `lang: Lang`, `theme: ThemePref`, `config_path: PathBuf` 필드를 더한다.
    - `AppState::open`은 `config.language.unwrap_or_else(|| detect_system_lang(sys_locale::get_locale().as_deref()))`로 언어를 정한다.
  - `pub fn cat(&self) -> &'static Catalog`
  - `pub fn set_language(&mut self, lang: Lang)`, `pub fn set_theme(&mut self, theme: ThemePref)`
    - 둘 다 곧바로 `save_prefs`를 부른다. 실패하면 `cat.fmt("prefs_save_failed", …)` 알림을 띄우고, 값은 세션에 그대로 적용한다.
  - `Dialog::Settings` 변형. 여는 요청은 `GateRequest::OpenDialog`를 거친다.
  - 창 제목, 상태 표시줄, 대화상자, 알림의 모든 문구는 `self.cat()`에서 온다.
  - 뷰:
    - `[⚙ 설정]` 버튼(상단 오른쪽)
    - 설정 대화상자: 테마는 라디오 3개, 언어는 `native_name` 목록. 닫기 버튼과 Esc.
    - 언어를 바꿀 때 `gpui_component::set_locale`도 부른다. `ko`면 `"en"`을 넘긴다.
    - 테마: `Theme::change(ThemeMode::Light|Dark, Some(window), cx)`. System이면 `Theme::sync_system_appearance(Some(window), cx)`를 부르고, 창의 외관 변경 구독(`window.observe_window_appearance`)으로 다시 맞춘다.
    - 테마를 바꿀 때마다 `font_family`(`FONT_FAMILY`)를 다시 적용한다.
    - 창 제목은 언어를 바꿀 때 `window.set_window_title`로 갱신한다.
  - 새 ui 키: `settings_title`, `settings_theme`, `theme_system`, `theme_light`, `theme_dark`, `settings_language`, `button_settings`, `button_close`. 5개 언어 모두에 넣는다.

- [x] **Step 1: 실패하는 테스트 작성** (`tests/app_state.rs`, TempDir 샌드박스 홈)
  - `set_language_keeps_session_state`: 값 하나를 편집하고 `set_language(En)`을 한다. `pending_count() == 1`, `can_undo()`, 선택 파일이 같고, `title()`에 한글이 없다.
  - `set_language_persists`: `set_language(Ja)` 뒤 `config.toml`을 다시 읽으면 `language == Some(Ja)`다.
  - `set_theme_persists`: `set_theme(Dark)` → `theme == Dark`
  - `prefs_save_failure_shows_toast_and_applies`: `config_path`를 읽기 전용 파일로 두고 `set_theme(Light)` → `self.theme == Light`, 알림 문구에 `prefs_save_failed`의 접두가 들어 있다.
  - `settings_dialog_goes_through_gate`: 조합 중 스냅샷이면 열리지 않고 `FINISH_INPUT_FIRST`에 해당하는 알림이 뜬다(기존 gate 테스트와 같은 방식).
  - `language_from_config_or_system`: config에 `language = "ru"`가 있으면 `lang == Ru`다.
- [x] **Step 2:** 실패 확인
- [x] **Step 3:** 구현한다. 뷰 코드에 남은 한국어 문자열 리터럴을 없앤다.
  - 확인: `grep -rnP "\"[^\"]*[\x{AC00}-\x{D7A3}]" crates/xvm-app/src --include=*.rs`에서 테스트와 주석 밖의 결과가 없어야 한다.
- [x] **Step 4:** `cargo test --workspace` PASS, clippy 경고 0. 샌드박스로 실행해 확인한다.
  - `XVM_MANAGER_HOME=<scratch> cargo run -p xvm-app`
  - 다크와 영어로 바꾸면 화면이 즉시 바뀐다. 다시 실행해도 유지된다.
- [x] **Step 5:** 커밋 `feat(xvm-app): 테마·언어 설정 대화상자와 즉시 적용`

### Task 8: 사이드바 제목, 파일 요약, 행 설명, 검색, 다듬기 2건

**Files:**
- Modify: `crates/xvm-app/src/tree_model.rs`, `row_text.rs`, `app_state.rs`, `views/{sidebar,tree_view,editors}.rs`, `ui.toml` 5개(새 키)
- Test: `crates/xvm-app/tests/tree_model.rs`, `tests/app_state.rs`, `tests/row_text.rs`

**Interfaces:**
- Consumes: `Descriptions::{get, describe, file_title, file_summary}`, `AppState::lang`
- Produces:
  - `tree_model::rows(session, file, state, filter, desc: &Descriptions) -> FileView`: 인자 하나를 더한다. 기존 호출부(Task 4의 `describe::coverage` 포함)를 모두 고친다. coverage는 `Row.help.is_some()`으로 세도록 단순화해도 된다.
  - `Row`에 `pub help: Option<String>`(1·2층 설명)을 더한다. 기존 `description`은 `.xc` 주석 그대로다.
    - Inherited 행의 `help`: `source` 위치로 `describe`한 결과다.
  - 필터는 키, 값에 더해 `help`도 맞춘다(대소문자 무시, 기존 규칙과 같음).
  - `FileEntry`에 `pub title: String`(카탈로그 제목, 없으면 파일 이름)과 `pub subtitle: Option<String>`(카탈로그 제목이 있을 때만 파일 이름)을 더한다.
  - 사이드바는 검색어로 파일을 걸러 낸다. 제목이나 파일 이름이 검색어를 포함하는 파일만 보인다. 이 조건과 상관없이 트리에 맞는 행이 있는 선택 파일은 남긴다.
  - `AppState::file_summary(&self) -> Option<String>`: 카탈로그 요약
  - 행 표시:
    - 1줄: 키와 값
    - 2줄: `help`가 있으면 help, 없으면 `description`. 한 줄로 쓰고 넘치면 말줄임한다.
    - 툴팁: help, 빈 줄, `description` 원 주석. 둘 중 있는 것만 보인다.
  - 여러 줄 문자열 행: 값 자리에 흐린 원문과 꼬리표 `cat.ui("multiline_readonly")`를 둔다.
  - 상속 행:
    - 꼬리표는 `cat.ui("inherited_tag")`(짧게, 예: "상속")다.
    - 2줄은 help가 있으면 help, 없으면 `cat.fmt("inherited_from", [("file",…),("path",…)])`다.
    - 툴팁에는 둘 다 보인다.
  - 파일 머리 영역: `제목 · 파일 이름`, 그 아래 요약 한 줄, 그 아래 기존 `.xc` 파일 머리 설명(있으면 흐리게, 접힘)
  - 새 ui 키: `multiline_readonly`, `inherited_tag`, `inherited_from`(`{file}`, `{path}`). 5개 언어 모두에 넣는다.
  - `row_text::inherited_text`와 `ref_source_text`도 카탈로그를 받게 바꾼다.

- [x] **Step 1: 실패하는 테스트 작성**
  - `help_from_file_path_layer`: fixture `hitLog.xc`의, ko 카탈로그에 entry가 있는 경로 한 개의 행 → `help == Some(<ko text>)`
  - `help_from_glossary_layer`: 용어집 키 `x`를 가진 행 → `help`가 glossary `x` 텍스트다.
  - `comment_kept_separately`: `.xc` 주석이 있는 행 → `description`은 v1과 같은 주석이다.
  - `inherited_row_help_uses_source`: `battleLabelsTemplates.xc:def.hitLogBackground`의 상속 행 → `help`가 원본 위치로 찾은 설명과 같다.
  - `filter_matches_help_text`: ko help 텍스트의 일부로 필터 → 그 행과 조상만 나온다.
  - `file_entries_title_and_subtitle`: `hitLog.xc` → `title`은 ko 제목, `subtitle == Some("hitLog.xc")`
  - `file_entries_unknown_file_title_is_name`: TempDir 프로필에 `myCustom.xc` 추가 → `title == "myCustom.xc"`, `subtitle == None`
  - `sidebar_filter_by_title`: 검색어가 ko 제목의 일부면 그 파일만 남는다.
  - `language_switch_changes_titles`: `set_language(En)` → `hitLog.xc` 제목이 en 제목이다.
- [x] **Step 2:** 실패 확인
- [x] **Step 3:** 구현한다. 색은 `cx.theme()` 토큰만 쓴다. 흐린 글자는 `muted_foreground`다. 색 견본에는 `theme.border` 테두리를 두른다.
- [x] **Step 4:** `cargo test --workspace` PASS, clippy 경고 0. 샌드박스로 실행해 확인한다.
  - 라이트와 다크에서 사이드바 제목과 부제목, 행 설명, 툴팁, 여러 줄 꼬리표, 상속 행이 보인다.
  - vehicleNames를 펼쳐도 스크롤이 매끄럽다.
- [x] **Step 5:** 커밋 `feat(xvm-app): 파일 제목·요약과 항목 설명 표시`

### Task 9: 수동 체크리스트와 문서

**Files:**
- Modify: `docs/manual-checklist.md`, `README.md`

- [x] **Step 1:** `docs/manual-checklist.md`에 "v1.1" 절을 더한다(항목마다 `- [ ]`).
  - 시스템 테마에서 Windows 다크/라이트를 바꾸면 앱이 즉시 따라간다.
  - 라이트·다크 각각에서 흐린 행, 경고 배너, 색 견본 테두리, 대화상자, 선택 행이 읽힌다.
  - 다섯 언어를 차례로 고른다. 모든 버튼, 대화상자, 알림, 창 제목이 그 언어로 바뀐다. 다시 실행해도 유지된다.
  - 일본어와 중국어 글자가 깨지지 않는다(□ 없음).
  - 저장 충돌과 실패를 언어마다 하나씩 만들고, "원본 파일은 변경되지 않았습니다"에 해당하는 문장이 한 번만 나오는지 본다.
  - 사이드바 제목과 부제목, 파일 요약, 행 설명, 툴팁의 원 주석을 확인한다.
  - 여러 줄 꼬리표와 상속 행 설명을 확인한다.
  - 카탈로그에 없는 파일이 있는 프로필(windfury 등)에서 파일 이름이 제목으로 보인다.
  - 한글 IME로 검색어를 입력해 설명으로 찾는다.
  - `config.toml`에 사용자 주석을 넣은 뒤 테마를 바꿔도 주석과 `root`가 남는다.
- [x] **Step 2:** `README.md`에 테마·언어 설정과 `config.toml`의 새 키를 적는다.
- [x] **Step 3:** **사람 확인** — 사용자가 v1.1 절을 수행하고 결과를 표시한다.
- [x] **Step 4:** 커밋 `docs: v1.1 수동 체크리스트와 사용 안내`

## 진행 결과와 v1.2 후보

- 2026-12-13 사용자가 수동 체크리스트 v1.1 절 20개 항목을 모두 통과로 확인했다. 최종 리뷰 판정은 "머지 가능"이다(테스트 308개, clippy 경고 0).
- 실행 중에 조정자가 내린 판단
  - 세션 오류값에 구조화된 `Arc<StoreError>`를 담는 것을 "덧붙이기" 범위로 허용했다(Display와 동작은 그대로다).
  - 검색 중에도 상속 행을 숨기지 않는다. 키, 표시값, 설명, 원본 주석으로 맞추고, 일치한 컨테이너를 펼치면 함께 보인다(v1 규칙을 대체한다).
  - 선택한 파일은 검색어와 상관없이 사이드바에 남는다. 맞는 행이 없으면 "맞는 항목이 없습니다"를 보인다.
  - `language` 키가 없으면 테마를 바꿔도 언어를 기록하지 않는다. Windows 언어를 계속 따른다.
- v1.2 후보
  - 오류 화면에 설정 버튼 두기
  - `BadBootFile` 상세 문구 다국어화
  - `save_not_loaded`에서 파일 이름이 두 번 나오는 문제
  - 여러 줄 값이 `"`+개행으로 시작하면 첫 줄이 `"` 한 글자로 보이는 문제
  - 상속 행 description을 찾을 때의 선형 탐색
  - 앱 계획서 끝 절의 남은 v1.1 후보
