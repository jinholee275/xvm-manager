# xvm-manager
WOT XVM Mod Setting Manager

World of Tanks XVM 모드 설정(`.xc`)을 GUI로 편집하는 Windows 데스크톱 앱이다.

## 빌드와 실행

```bash
cargo run -p xvm-app            # 디버그 빌드: 샌드박스 모드(기본)
cargo run -p xvm-app -- --real  # 디버그 빌드로 실제 폴더를 연다
cargo run -p xvm-app --release  # 릴리스 빌드: 항상 실제 폴더를 연다
```

`gpui-component`를 git rev로 고정해 쓰므로 첫 빌드에는 GitHub 접근이 필요하다.

### 샌드박스와 실제 폴더

- 디버그 빌드는 `--real`이 없으면 샌드박스에서 동작한다. 첫 실행에 `config.toml`의 루트에서 `*.xc`만 바이트 그대로 복사해 `<base>\sandbox\xvm`을 만든다(`py_macro`는 제외). 이후에는 이미 있는 복사본을 덮어쓰지 않는다. 실제 폴더는 읽기만 한다.
- 릴리스 빌드와 `--real`은 `config.toml`의 루트(`root`)를 직접 편집한다. 저장은 사용자 조작으로만 일어나며, 저장 전에 항상 백업한다.

## 설정과 데이터 위치

테마와 언어는 앱 상단의 [설정]에서 바꾼다. 테마는 시스템, 라이트, 다크 중 고를 수 있다.

`<base>`는 환경 변수 `XVM_MANAGER_HOME`이 있으면 그 값이고, 없으면 `%APPDATA%\XvmManager`다.

| 항목 | 위치 |
| --- | --- |
| 설정 | `<base>\config.toml` |
| 백업(실제 폴더) | `<base>\backups` (릴리스 빌드·`--real`. 앱의 [백업 폴더 열기] 버튼으로 연다) |
| 백업(샌드박스) | `<base>\sandbox\backups` (디버그 빌드 샌드박스. 실제 폴더 백업과 섞이지 않는다) |
| 로그 | `<base>\logs` (`xvm-manager.log`, 날짜별 파일) |
| 샌드박스 | `<base>\sandbox\xvm` |

`config.toml`은 선택이며, 없으면 기본 루트를 쓴다. `root`는 비어 있지 않은 절대 경로여야 한다(아니면 설정 오류로 열지 않는다). 경로는 작은따옴표(리터럴 문자열)로 쓰면 백슬래시를 이스케이프하지 않아도 된다.

```toml
root = 'C:\Games\World_of_Tanks_ASIA\res_mods\configs\xvm'
```

기본 루트는 위의 경로다. 루트에는 `xvm.xc`가 있어야 한다.

| 키 | 값 | 기본값 |
| --- | --- | --- |
| `theme` | `"system"`, `"light"`, `"dark"` | `"system"` (Windows의 라이트·다크 설정을 따름) |
| `language` | `"ko"`, `"en"`, `"ru"`, `"ja"`, `"zh-CN"` | Windows 언어를 따름 (지원 언어를 고를 수 없으면 영어) |

두 키를 생략하거나 알 수 없는 값을 넣으면 각 키의 기본값을 쓴다.

## 백업 복원

편집 중인 변경을 저장하거나 되돌린 뒤 아래 막대의 [백업 복원]을 누른다. 저장 기록에서 되돌아갈 시점을 고르면 복원할 수 있는 바뀐 파일에 체크가 표시된다. 복원할 파일만 체크하고, 파일 이름을 눌러 미리보기에서 바뀔 줄을 확인한 뒤 [선택한 N개 복원]을 누른다.

복원 직전의 파일은 “복원 전” 기록에 남는다. 방금 한 복원을 되돌리려면 그 기록을 고르고 되돌릴 파일을 체크해 다시 복원한다.

## 고를 값

`align`처럼 고를 값이 정해진 문자열 항목은 드롭다운으로 편집한다. 현재 값이 목록 밖에 있으면 “(목록에 없음)”과 함께 표시된다. 다른 값을 고르기 전까지 현재 값이 유지된다.

## 설명과 값 목록 기여

파일 제목과 요약, 설정 항목 설명은 `crates/xvm-app/locales/<lang>/xvm.toml`에 있다. 해당 언어의 파일에서 `name`과 `path`로 항목을 찾아 `title`, `summary`, `text` 중 해당 문구를 수정하고 풀 리퀘스트를 연다.

드롭다운의 값 목록은 `crates/xvm-app/locales/choices.toml`에 있다. 공통 키는 `[keys]`에, 파일별 목록은 `[[file.entry]]`에 추가한다. 공식 `default` fixture의 주석에서 확인한 값만 넣고, 항목 바로 위에 파일과 줄 번호를 TOML 주석으로 남긴다(`# default/markersAliveNormal.xc:94`).

## 단축키

| 키 | 동작 |
| --- | --- |
| Ctrl+Z | 되돌리기 |
| Ctrl+Y | 다시 실행 |
| Ctrl+S | 변경 내역 보기 및 저장 |
| Ctrl+F | 검색 |

## 확인

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
```

화면과 IME는 자동 테스트로 확인할 수 없다. [수동 체크리스트](docs/manual-checklist.md)를 따른다.
