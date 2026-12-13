# XVM Manager v1.9 설계: 배열 요소 복제와 삭제

- 기반: v1.8(`main` `cdc3692`)
- 범위 출처: 2026-12-14에 정한 3단계 중 2단계. v1.8의 멤버 삭제(`member_removal`)를 배열 요소로 넓히고, 복제를 더한다.

## 1. 의도와 범위

XVM 설정에는 구간 표(`alpha.xc`의 `hp`, `colors.xc`의 단계별 색), 표시 목록(`battleLabels.xc`의 `formats`, `extraFields`) 같은 배열이 많다. 지금은 요소 값만 고칠 수 있고 구간을 하나 더 넣거나 빼려면 파일을 직접 고쳐야 한다.

| # | 고친 뒤 |
|---|---|
| 1 | 배열 요소 행에 [복제]가 있다. 누르면 그 요소의 원문을 그대로 바로 뒤에 하나 더 넣는 편집이 보류된다 |
| 2 | 배열 요소 행에 [삭제]가 있다. 누르면 그 요소를 지우는 편집이 보류된다 |
| 3 | 보류 중인 배열은 저장 전에도 바뀐 모양(미리보기)으로 보이고, 저장 전에는 그 배열 안 값을 편집할 수 없다. 되돌리기(undo)로 취소한다 |

**비목표:** 새 빈 요소 추가, 요소 순서 바꾸기, 한 배열에 구조 변경 여러 개 동시 보류, 배열이 아닌 키 추가·삭제(v2.0), 요소 위 주석 복제

**반목표**
- 바뀐 범위 밖 바이트가 바뀐다(BOM, 줄바꿈, 주석, 정렬 공백 포함).
- 쉼표가 남거나 빠져 파싱되지 않는다.
- 다른 곳의 매크로가 가리키던 요소가 조용히 다른 요소로 바뀐다(인덱스가 밀린다).

## 2. 접근 방법

- **xc-core에 요소 편집 함수를 둔다(선택).** `element_removal(doc, array, index) -> Option<Edit>`, `element_duplicate(doc, array, index) -> Option<Edit>`. 삭제는 `member_removal`과 같은 줄·쉼표 규칙을 공유한다(공통 함수로 묶는다).
- **배열당 구조 변경 하나만 보류(선택).** 인덱스가 밀린 상태에서 값 편집을 함께 보류하면 저장 검증과 undo가 복잡해진다. 저장하면 다시 자유롭게 편집할 수 있다.
- 배열을 통째로 다시 쓰는 방법은 주석과 정렬을 잃어 버린다.

## 3. 설계

**xc-core**
- `element_removal`: v1.8 `member_removal`의 줄 단위·쉼표 규칙을 요소 span(값 span)에 똑같이 적용한다. 배열의 유일한 요소면 빈 배열 `[]`이 되게 지운다(괄호 사이 공백·줄바꿈은 그대로 둔다).
- `element_duplicate`: 요소 원문(값 span 텍스트)을 복사한다.
  - 요소가 제 줄에 있으면: 그 요소 줄 끝(같은 줄 뒤 주석 포함) 다음에 새 줄 `<같은 들여쓰기><원문>,`을 넣는다. 원래 요소가 마지막(뒤 쉼표 없음)이면 원래 값 바로 뒤에 `,`를 넣고 새 줄은 쉼표 없이 넣는다. 새 줄의 줄바꿈은 그 파일의 줄바꿈(CRLF/LF)을 따른다. 같은 줄 뒤 주석은 복제하지 않는다.
  - 한 줄 배열이면: 원래 값 바로 뒤에 `, <원문>`을 넣는다.
  - 결과는 하나의 `Edit`(필요하면 원래 바이트를 그대로 다시 쓰는 교체)로 표현하고, 결과 원문에서 원래 요소들의 원문이 바뀌지 않았는지 검증한다.
- `verify_with`에 요소 삭제·복제를 허용하는 경로를 더한다(해당 함수가 만든 편집과 정확히 같을 때만).
- 단위 테스트: LF/CRLF/BOM, 중간·마지막·유일 요소, 같은 줄 뒤 주석, 한 줄 배열, 여러 줄 객체 요소.

**xvm-session**
- `ChangeTarget::Element { array: NodePath, op: ElementOp }`(`Remove(index)` 또는 `Duplicate(index)`). `Session::remove_element(file, array, index)`, `Session::duplicate_element(file, array, index)`, `Session::array_pending(file, array) -> bool`.
- 거절 조건(`NotEditable`): 이미 그 배열에 구조 변경이 보류 중, 배열 안(하위 포함)에 값·매크로·덮어쓰기 편집이 보류 중, 또는 `index` 이상 요소(하위 포함)를 가리키는 매크로가 있음(미리보기 `Semantic` 사용처 수가 0보다 큼). 배열을 포함하는 객체에 보류된 덮어쓰기·되돌리기가 같은 범위를 건드리면 거절한다.
- 배열 구조 변경이 보류 중이면 그 배열 안 경로의 `set_value`, `detach_macro`, `override_inherited`, `revert_override`는 `NotEditable`이다.
- 미리보기와 저장은 다른 편집과 함께 적용한다. `diff_preview`: 삭제는 `path[i]: 원래 원문 → (삭제)`(`diff_removed` 재사용), 복제는 `path[i+1]: → 원문`(`old_text` 빈 문자열).

**xvm-app**
- 배열 요소 행(스칼라 요소 행과 객체·배열 요소의 머리 행)에 [복제], [삭제] 버튼. 보류 중인 배열에는 버튼 대신 배열 머리 행 둘째 줄에 `array_pending` 문구를 쓰고, 그 배열 안 행은 미리보기 원문으로 읽기 전용 표시한다.
- 새 로케일 키(5개 언어 `ui.toml`)
  - `button_duplicate_element`: ko "복제", en "Duplicate", ja "複製", ru "Дублировать", zh-CN "复制"
  - `button_remove_element`: ko "삭제", en "Remove", ja "削除", ru "Удалить", zh-CN "删除"
  - `array_pending`: ko "배열 구조 변경(저장 전) · 저장한 뒤 항목 값을 편집할 수 있습니다.", en "Array changed (not saved) · save to edit its items.", ja "配列の構造を変更（保存前）· 保存すると項目を編集できます。", ru "Массив изменён (не сохранено) · сохраните, чтобы редактировать элементы.", zh-CN "数组结构已更改（未保存）· 保存后才能编辑其中的项目。"
  - `element_edit_failed`: ko "배열 항목을 바꿀 수 없습니다. {msg}", en "Could not change the array item. {msg}", ja "配列の項目を変更できませんでした。{msg}", ru "Не удалось изменить элемент массива. {msg}", zh-CN "无法更改数组项目。{msg}"
- 실패 이유는 기존 메시지 경로(`messages.rs`)로 보이고 "원본 파일은 변경되지 않았습니다"를 함께 알린다.

## 4. 제약

AGENTS.md와 v1.5 계획서의 Global Constraints를 그대로 따른다(실제 폴더 금지, 샌드박스 확인, unwrap/expect 금지, 5개 언어 카탈로그, TDD, 확인 명령 3개).
