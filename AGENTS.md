# AGENTS.md — XVM Manager 작업 지침

World of Tanks XVM 모드 설정(`.xc`)을 GUI로 편집하는 Windows 데스크톱 앱(Rust)이다.

- 설계: `docs/superpowers/specs/2026-12-13-xvm-manager-design.md`
- 구현 계획: `docs/superpowers/plans/`

## 문서 작성

- 문서(설계, 계획, README, 주석으로 쓰는 설명, 커밋 메시지 본문)는 **한국어**로 쓴다.
- 코드 식별자(타입, 함수, 변수, 파일 이름)는 영어로 쓴다.
- 커밋 메시지는 Conventional Commits 형식이다. 접두사는 영어로, 설명은 한국어로 쓴다. 예: `feat(xc-core): 무손실 렉서`

## 구현 계획 진행

- `docs/superpowers/plans/`의 계획을 실행할 때는 Task가 끝날 때마다 계획서의 해당 Task 체크박스(`- [ ]` → `- [x]`)를 바로 체크한다. 마지막에 한꺼번에 체크하지 않는다.
- 체크박스 변경은 그 Task의 마무리 커밋에 포함하거나, 바로 이어서 `docs:` 커밋으로 남긴다.

## 실제 XVM 폴더 쓰기 정책 (필수)

- 실제 폴더: `C:\Games\World_of_Tanks_ASIA\res_mods\configs\xvm`
- 개발과 자동 테스트에서는 실제 폴더를 **절대 수정하지 않는다**. 읽기는 fixture를 복사할 때만 한다.
- 실제 폴더에 쓰는 주체는 완성된 앱뿐이며, 사용자 조작으로만 쓴다. 모든 저장 전에 백업한다.
- `py_macro/`의 `.py` 파일은 다루지 않는다.

## 테스트 fixture

- 커밋 대상: XVM 공식 `default` 프로필과 `xvm.xc`만 `tests/fixtures/xvm/`에 둔다.
- 다른 사람이 만든 프로필(windfury 등)은 `tests/fixtures/local/`에만 둔다. 이 폴더는 `.gitignore`로 제외되어 있으며, 폴더가 없으면 관련 테스트는 건너뛴다.
- `.xc` 파일은 바이트 그대로 보존한다(`.gitattributes`의 `*.xc -text`). 파일마다 BOM과 줄바꿈이 다르다(default는 CRLF, windfury는 BOM+CRLF, `xvm.xc`는 LF). 어떤 경우에도 변환하지 않는다.

## 코드 규칙

- 구조: Cargo 워크스페이스. 의존 방향은 `xvm-app → xvm-session → xvm-store → xc-core`다. GPUI 의존성은 `xvm-app`에만 둔다.
- 실제 XVM 폴더(와 샌드박스 XVM 사본의 편집 저장)에 쓰는 계층은 `xvm-store`뿐이다. 앱 자체 파일(`<base>`의 설정·로그·샌드박스 준비 복사)은 `xvm-app`이 쓴다.
- `unwrap`/`expect`는 테스트 밖에서 쓰지 않는다(clippy `unwrap_used`, `expect_used` = deny).
- 오류 타입은 계층별로 `thiserror`로 정의한다. 사용자에게 보이는 메시지는 `crates/xvm-app/locales/<lang>/ui.toml` 카탈로그에 5개 언어로 쓰고, 코드에 직접 쓰지 않는다. 실패했을 때는 "원본 파일은 변경되지 않았습니다"(`untouched`)를 함께 알린다.
- TDD로 작업한다. 실패하는 테스트를 먼저 쓴다.

## 확인 명령

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
```
