# M4 계획 (초안): 격리함 — 옮기기, 복원, 완전 삭제, 기록, 영수증

> **현재 상태 (2026-12-28): 초안.** 사용자 결정 Q1~Q4(아래 "결정됨")를 반영했다. 다음은 `/plan-eng-review`(사용자 2026-12-28: 디자인 리뷰는 생략하고 화면은 `DESIGN.md`를 따른다). 리뷰가 끝나면 구현하고, 끝나면 M3b처럼 감사 세션을 돌린다.

기준 문서: [SPEC.md](../../SPEC.md) v1.12(안전 규칙, S1~S12, "5. 격리함", M4 완료 조건), 설계 문서 [clearcache-reclaim-core.md](../designs/clearcache-reclaim-core.md) "격리와 영수증", [m3-rules.md](m3-rules.md)의 "다음 단계로 미루는 것 > M4"와 "남은 할 일 > M4 전에 볼 것".

이 단계는 **처음으로 디스크를 바꾸는 코드**를 만든다. 판단이 애매하면 막는 쪽(fail closed)을 고르고, 기록 없이 옮기거나 지우는 길은 하나도 두지 않는다.

## 완료 기준

SPEC "개발 단계" M4 행을 그대로 따르고, 이 계획에서 생긴 기준을 더한다.

- TestZone 폴더를 격리했다가 복원하는 데 성공한다. 파일이 열린 폴더는 "사용 중"이고, TestZone 밖은 거부된다(디버그 빌드).
- 파일 손실 방지 규칙 S1~S12를 각각 검증하는 테스트가 모두 통과한다. 테스트 이름에 규칙 번호를 붙인다(`s1_purge_does_not_follow_junction`). 모두 `C:\ClearCache_TestZone` 안에서 실행한다.
- 확보량이 "계산 중"이거나 취소된 폴더는 격리되지 않고 예상 합계에서 빠진다(D13).
- 격리·복원·완전 삭제·거부가 모두 `action_log`에 남는다. 앱이 이동 도중에 꺼져도 다음 실행 때 항목이 어디 있는지 기록과 디스크가 맞춰진다.
- 완전 삭제 뒤 영수증에 실측 확보량(`GetDiskFreeSpaceExW` 차이)과 실패 개수가 나온다.
- 관리자 권한으로 실행하면 격리·복원·완전 삭제가 모두 거부된다.

## 범위

**이번에 하는 것**
- 격리함 폴더(사용자별, ACL), SQLite 기록(`quarantine`, `action_log`, `receipts`), 이동 도중 꺼짐 복구.
- 격리: 선택한 행을 하나씩 다시 검사하고(S3) 핸들로 옮긴다. Temp 가상 행은 구성원마다(D10).
- 복원: 원래 위치 검사(S12), 충돌 세 가지 선택, 다른 위치 고르기(Rust 폴더 선택 창, Q2).
- 완전 삭제: 링크를 따라가지 않고(S1) 핸들로 지운다. 일부 삭제 상태와 재시도(S5), 영수증.
- 관리자 실행 차단, 한 사용자에 앱 하나만, 디버그 빌드 TestZone 제한.
- 선행 작업: 등록하지 않는 동기화 도구 조사와 감지(2차 감사 B2, T0).
- M3에서 넘어온 것: `node_modules` 안의 저장소(Q3), `get_selection`의 세대, M2 행의 읽기 실패(아래 "M3에서 넘어온 것").
- 화면: 선택 바의 격리 버튼과 격리함 용량, 격리 진행과 결과, 격리함 화면, 완전 삭제 확인, 복원 충돌, 영수증, 7일 알림, 관리자 안내 줄.

**하지 않는 것**
- 드라이브마다 격리함(SPEC v2 아이디어). 다른 드라이브는 지금처럼 선택 단계에서 막는다(Q1).
- 자동 삭제(7일이 지나도 알림만).
- 앱 연결·잔여 앱 데이터(M4b), AI(M5), 다크 모드·필터 탭·딥링크(M6).
- 공식 도구 실행(DISM, `powercfg`). M4도 글로만 안내한다.

## 결정됨

| | 질문 | 결정(사용자 2026-12-28) |
| --- | --- | --- |
| Q1 | 다른 드라이브의 폴더 | 선택 단계에서 막는다. 이미 M3의 `Blocked::ReadOnlyVolume`("보기 전용 드라이브")이 시스템 드라이브가 아닌 스캔을 막고 있어 그대로 둔다. 격리 직전 볼륨 검사(S10)는 따로 한다. |
| Q2 | 원래 위치로 복원할 수 없을 때 | M4에서 "다른 위치에 복원"을 만든다. Rust가 Windows 폴더 선택 창(`IFileOpenDialog`, 폴더 모드)을 띄우고, 고른 위치는 원래 위치와 같은 검사(S12, S10)를 거친다. 경로는 화면을 거치지 않는다. |
| Q3 | `node_modules` 안에 직접 clone한 저장소 | 자동 체크와 묶음 누름에서 빼고, 직접 누르면 강한 경고("안에 git 저장소가 있습니다: <패키지>")를 거쳐야 고를 수 있다. 격리 직전 검사도 같은 것을 다시 본다. |
| Q4 | 리뷰 | 초안 → `/plan-eng-review` → 구현 → 감사 세션. 디자인 리뷰는 생략하고 `DESIGN.md`를 따른다. |

**M3에서 이미 정해 넘어온 요구사항**(`m3-rules.md` "다음 단계로 미루는 것 > M4", 사용자 결정): 세대가 다르면 무조건 거부하고 거부도 기록(D4); Temp 구성원별 격리와 사용 중·최근 항목 건너뛰기(D10); 선택 합계는 표시용이고 격리 판단은 직전 재검사로만(D18); 대상은 `ScanResult::targets(id)`로만(T5 감사 1); Temp 나이·크기는 격리 직전 핸들로 다시 잼(T5 감사 4); 검사와 이동 사이 바꿔치기를 핸들로 막음(1차 감사 4); 관리자 실행 차단; 커맨드는 경로 문자열을 받지 않음(1차 감사 12); 디스크를 바꾸는 호출은 모두 `paths::verbatim()`(집중 검토); 8.3 모양 이름은 긴 이름으로 기록(S12); 경고 모달 두 종류에 "격리는 격리함에서 복원할 수 있습니다"(3A); 격리함 용량은 선택 바의 격리 버튼 옆(7A).

## 구조

```
src-tauri/src/core/
  quarantine/                (eng 리뷰 D2: 파일 6개)
    mod.rs        격리 작업(선택 → 항목별 검사 → 이동 → 기록), 진행·결과 이벤트, 알려진 앱 실행 여부(S6)
    store.rs      SQLite: 스키마, 버전, quarantine·action_log·receipts, 매니페스트, 복구(reconcile)
    guard.rs      "여기서 디스크를 바꿔도 되나"의 한 곳: 격리함 루트와 사용자 SID 폴더 만들기·확인(S4, ACL),
                  관리자 토큰, 한 사용자 한 앱(이름 있는 뮤텍스), 디버그 TestZone 제한
    restore.rs    복원(S12, 충돌, 다른 위치)
    purge.rs      완전 삭제(S1, S5, S8), 영수증
    fsops.rs      핸들 기반 기본 동작: 열기, 파일 ID·볼륨, 상위 사슬, 핸들 rename, 삭제
                  (디스크를 바꾸는 함수는 모두 guard.rs의 허가를 받아야 부를 수 있다)
    tests/        S1~S12와 아래 "테스트"
  scan/syncroots.rs  T0에서 찾은 동기화 도구 감지 소스를 더함
src-tauri/src/commands.rs  quarantine_selected, list_quarantine, restore_item, purge_items, …
src/components/QuarantineView.tsx, QuarantineResult.tsx, PurgeModal.tsx, RestoreConflictModal.tsx
src/lib/quarantine.ts      문장·상태 도우미(테스트 대상)
```

의존성: `rusqlite`(`bundled`)를 더한다(M5의 규칙 DB도 같은 파일을 쓴다). `windows` 크레이트 기능을 더한다: `Win32_Security_Authorization`(SDDL), `Win32_System_Threading`(토큰·뮤텍스·프로세스), `Win32_System_ProcessStatus`, `Wdk_Storage_FileSystem`(핸들 기준 이동 `NtSetInformationFile`·상대 열기 `NtCreateFile`, eng 리뷰 D3). 새 Tauri 플러그인은 쓰지 않는다(폴더 선택 창은 Rust에서 COM으로 직접 연다). `capabilities`는 그대로다.

## 설계

### 1. 격리함 위치와 보호(S4)

- 릴리스: `<시스템 드라이브>\ClearCache_Quarantine\<사용자 SID>\<YYYY-MM-DD>\<항목 id>\`. 시스템 드라이브는 `GetSystemWindowsDirectoryW`의 드라이브다(지금 `ReadOnlyVolume` 판정과 같은 기준).
- 디버그: `C:\ClearCache_TestZone\ClearCache_Quarantine\<SID>\…`. 디버그 빌드는 TestZone 밖을 바꾸지 않으므로(SPEC 아키텍처 경계) 격리함도 TestZone 안에 둔다. 테스트는 픽스처 안에 루트를 주입한다.
- 루트는 하나의 설정 값(`QuarantineRoot`)이다. 스캔 제외(`policy.rs`의 `QUARANTINE_DIR`)와 보호 판정(`protect.rs`의 `Reason::Quarantine`)은 지금 "드라이브 루트 바로 아래의 이름"만 본다. 이것을 **설정된 루트 경로와 비교**하도록 바꾼다(디버그 루트도 스캔에서 빠지고 선택할 수 없게). 이름 비교는 그대로 남긴다(다른 사용자의 루트, 옛 위치).
- 사용자 SID 폴더는 만들 때 보호된 DACL을 건다: `D:P(A;OICI;FA;;;<사용자 SID>)(A;OICI;FA;;;SY)`(상속 끊음, 해당 사용자와 SYSTEM만). 루트 자체는 상속 ACL 그대로 둔다(다른 사용자도 자기 SID 폴더를 만들 수 있게).
- **작업마다 확인**: 루트·SID 폴더·날짜 폴더가 리파스 포인트가 아니고, SID 폴더의 소유자가 현재 사용자이고, DACL이 위와 같아야 한다. 다르면 소유자가 현재 사용자일 때만 DACL을 다시 걸고, 아니면 모든 작업을 거부한다("격리함 폴더를 확인할 수 없습니다").
- 각 항목 폴더(`<항목 id>\`)에는 항목 자체(원래 이름 그대로) 하나만 있다. 매니페스트는 그 옆의 `<날짜>\<항목 id>.json`(원래 경로의 긴 이름, 크기, 옮긴 시각, 파일 ID, 앱 버전)이다. 항목 폴더 안에 두면 이름이 `manifest.json`인 항목(Temp 구성원 등)과 부딪친다(eng 리뷰 A5). DB가 사라져도 매니페스트로 기록을 다시 만든다.

### 2. 기록(SQLite)

- 파일: `%LOCALAPPDATA%\ClearCache\clearcache.db`(셸 알려진 폴더로 얻음). 디버그 빌드는 `clearcache-debug.db`. 사용자별이므로 다른 SID의 항목은 처음부터 보이지 않는다(S4).
- 테이블(SPEC "데이터 구조"를 넓힘):
  - `schema_version(version)`.
  - `quarantine(id INTEGER PRIMARY KEY AUTOINCREMENT, original_path, item_name, day, is_dir, size_logical, size_exclusive NULL, file_id, moved_at, status, remaining_bytes NULL, restore_path NULL, note NULL)`(T2에서 고침, "T2 기록"). `status`: `moving` / `held` / `restoring` / `purging` / `partial` / `restored` / `deleted` / `missing` / `orphan`. id는 다시 쓰지 않는다(AUTOINCREMENT): 복원·완전 삭제 커맨드가 받는 id가 다른 항목을 가리킬 수 없다.
  - `action_log(at, action, path, size_bytes, result, error, detail)`. `action`: `quarantine` / `restore` / `purge` / `refused` / `reconcile`.
  - `receipts(id, at, entry_ids, expected_bytes, measured_bytes, failed_items, free_before, free_after, note)`.
- **DB를 열거나 쓸 수 없으면 격리·복원·완전 삭제를 모두 거부한다.** 기록 없이 옮기지 않는다. 깨진 DB는 지우지 않고 옆으로 옮긴 뒤(`clearcache.db.broken-<시각>`) 새로 만들고, 매니페스트로 격리 기록을 되살린다.
- **먼저 기록하고 옮긴다(write-ahead)**: `status=moving` 행(id를 얻음) → 항목 폴더와 매니페스트 → rename → 도착 확인 → `held`(T2에서 순서를 고침, "T2 기록"). 삭제는 `purging` → `deleted` 또는 `partial`. 복원은 `restoring` → `restored`.
- **옮긴 뒤 기록 갱신이 실패하면**(디스크 가득 참, DB 잠김; eng 리뷰 A6): 그 작업의 남은 항목을 멈추고, 그 자리에서 맞추기(아래)를 한 번 돌린다. 행은 `moving`으로 남아 다음 시작 때도 맞춰진다. 결과에 "기록을 갱신하지 못해 멈췄습니다"와 옮겨진 항목을 보인다(격리함 화면에서 보임).
- **시작할 때 맞추기(reconcile)**, 결과는 `action_log`의 `reconcile`:
  - `moving`: 항목 폴더 안에 파일 ID가 같은 항목이 있으면 `held`. 원래 위치에 있으면 행과 빈 항목 폴더를 지운다(옮기기 전에 꺼짐). 둘 다 없으면 `missing`.
  - `restoring`: 같은 방법으로 `held` 또는 `restored`.
  - `purging`: `partial`로 바꾸고 남은 크기를 다시 잰다.
  - 행이 없는 항목 폴더: 매니페스트로 `held` 행을 만든다(note "기록을 다시 만듦"). 매니페스트도 없으면 목록에 "기록 없는 항목"으로 보이고 복원은 막고(원래 위치를 모름) 완전 삭제만 허용한다.
  - `held`인데 항목 폴더가 없으면 `missing`("격리함 밖에서 지워졌거나 옮겨졌습니다").

### 3. 격리 흐름

커맨드 `quarantine_selected(generation, seq, ids)`가 백그라운드 작업 하나를 시작하고, 항목마다 진행·결과 이벤트를 보낸다. 한 번에 작업 하나(격리·복원·완전 삭제 공통 잠금). 항목 사이에서 취소할 수 있다(진행 중인 rename은 끝낸다).

**작업 전체의 관문**(하나라도 실패하면 아무것도 옮기지 않고 거부를 기록):
1. 관리자 토큰이 아니다(`guard.rs`).
2. 세대가 현재 스캔과 같고 순회 중이 아니다(D4). 다르면 무조건 거부.
3. `ids`가 Rust 선택 상태의 "선택됨" 행 집합과 정확히 같고 `seq`가 최신이다. 다르면 `Changed`(M3b M-2와 같은 원칙: 화면이 본 것과 Rust가 아는 것이 다르면 옮기지 않음). 계산 중·취소됨·실패 행은 선택됨이 아니므로 자연히 빠진다(D13). 선택 상태는 **무엇을 옮길지(의도)**일 뿐 안전 근거가 아니다(D18). 안전은 아래 항목별 검사로만 정한다.
4. DB가 열리고, 격리함 루트·SID 폴더 확인(1절)을 통과한다.
5. 동기화 루트를 다시 감지하고 새 `ProtectContext`를 만든다(S7). 감지 소스가 전부 실패하면 사용자 폴더 안 항목은 모두 거부.

**항목별 검사**(앞에서부터, 처음 걸린 이유로 그 항목만 거부하고 다음 항목으로):
1. 대상은 `targets(id)`로만 얻는다. 막힌 행은 그 이유로 거부. Temp 가상 행은 구성원 경로 목록이고, 아래 검사를 구성원마다 한다.
2. 디버그 빌드: 대상이 TestZone 안이 아니면 거부.
3. `check_item(ctx, path, snap, stops)`: 보호 경로, 동기화 루트, 클라우드 속성(S8), 리파스 포인트(S9), 하위의 보호 대상·가상 디스크·자격 증명·읽기 실패(S2, S11). M2 허용 목록 행도 같은 검사라 스캔 뒤 못 읽게 된 하위 폴더는 여기서 막힌다("M3에서 넘어온 것" 2).
4. 규칙·처리 방식 일치(S3): 항목 경로와 상위를 다시 읽어 `Facts`를 만들고 `judge`를 다시 부른다. 처리 방식이나 등급이 스캔 때와 **하나라도 다르면** "스캔 뒤 바뀜: 판정"으로 거부한다(SPEC S3 "스캔 이후 무언가 바뀌었으면 거부", 미결 E2를 이것으로 정함).
5. 규칙 폴더 안의 저장소(Q3): 스캔이 "안에 git 저장소 있음"으로 표시하지 않은 행인데 지금 안에 `.git` 폴더가 있으면 `Changed`로 거부.
6. 같은 볼륨(S10): 항목의 볼륨 번호가 격리함 루트의 볼륨 번호와 같아야 한다(비교 함수 주입으로 테스트).
7. 알려진 앱 실행 중(S6): 그 행의 규칙에 앱 목록이 있고(규칙 파일의 `apps`, 예: `ollama.exe`) 그 앱이 실행 중이면 "<앱>을 먼저 종료하세요"로 거부. 프로세스 목록을 얻지 못하면 그 행은 "실행 여부를 확인하지 못함"으로 거부(막는 쪽).
8. Temp 구성원(D10, T5 감사 4): 각 파일을 핸들로 열어(`GetFileInformationByHandle`, 공유 모드 읽기·쓰기·삭제) 마지막 쓰기 시각을 다시 잰다. 기준일 안이면 "최근에 바뀜"으로 건너뛴다.
9. **핸들로 고정**(1차 감사 4): 항목을 `DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE`, `FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS`, 공유 읽기·쓰기·삭제로 연다. 핸들의 속성에 리파스가 없고, 볼륨 번호와 파일 ID(`FILE_ID_INFO`)가 스캔 때 기록과 같아야 한다(eng 리뷰 D5: 정리 뒤 고를 수 있는 행과 Temp 구성원만 열어 기록한 값). 상위 경로의 구성요소를 위에서부터 핸들로 열어 링크가 아닌지 확인하고, **공유 모드에서 삭제를 빼고 이동이 끝날 때까지 쥐고 있는다**(그동안 상위를 바꿔치기할 수 없음).
10. 먼저 기록: DB `moving` 행(id), 날짜 폴더·항목 폴더 만들기(ACL 상속), 매니페스트 `<항목 id>.json`("T2 기록").
11. 이동(eng 리뷰 D3): 항목 핸들에 `NtSetInformationFile(FileRenameInformationEx)`을 건다. `RootDirectory`는 항목 폴더의 핸들, 이름은 원래 이름(구성요소 하나), 덮어쓰기 없음(`ReplaceIfExists` 끔). Win32 `SetFileInformationByHandle`은 문서가 `RootDirectory`를 NULL로 두라고 해서 쓰지 않는다. 복사로 대신하지 않는다(S10).
    - 실패(공유 위반, 접근 거부, 그 밖의 오류): 아무것도 옮겨지지 않았다(S6). "사용 중"은 `STATUS_SHARING_VIOLATION`·`STATUS_ACCESS_DENIED`·`STATUS_LOCK_NOT_GRANTED`일 때만 쓰고, 나머지는 오류 코드와 함께 "옮기지 못함"으로 보인다(eng 리뷰 C2). 빈 항목 폴더와 DB 행을 지우고 "사용 중"(공유 위반·접근 거부) 또는 오류 문장으로 거부를 기록한다. 항목 하나의 실패는 다른 항목을 막지 않는다.
12. 도착 확인: 항목 폴더 안의 항목을 경로로 다시 열어 파일 ID가 같은지 본다. 다르면 핸들로 되돌리고 거부를 기록한다.
13. DB `held`, `action_log`에 `quarantine`, 결과 이벤트.

**옮긴 뒤 스캔 결과**: 옮긴 행은 "격리함으로 옮김"(새 `Blocked::Quarantined`)이 되어 다시 고를 수 없고 선택에서 빠진다. 상위 폴더 크기는 고치지 않고, 결과 줄에 "크기는 다시 스캔하면 맞춰집니다"를 적는다.

**작업 결과**: "N개 옮김 · 지금 확보 0 · 비우면 예상 X" + 건너뛴 항목과 이유("사용 중", "최근에 바뀜", "스캔 뒤 바뀜: <이유>", "<앱> 실행 중", "보호 대상" 등). 예상 X는 기록한 확정 확보량의 합(없으면 최대치를 따로)이고 표시용이다.

### 4. 복원(S12, Q2)

커맨드 `restore_item(entry_id, how)`. `how`: `Original` / `SideBySide` / `KeepExistingPurgeCopy` / `PickLocation`. 스캔 세대가 아니라 격리 기록 id를 받는다(eng 리뷰 D4: 다시 쓰지 않는 id와 상태 확인이 세대 확인의 목적을 지킨다. 완전 삭제도 같음. SPEC 문구는 T10에서 고친다).

1. 관리자 아님, DB, 격리함 확인. 상태가 `held`(또는 매니페스트로 되살린 `held`)여야 한다.
2. 항목 폴더 안의 항목을 핸들로 열어 파일 ID가 기록과 같고 리파스가 아닌지 본다.
3. 목적지: `Original`은 기록한 원래 경로(긴 이름). 새 `ProtectContext`(동기화 루트 다시 감지)로 목적지가 보호 경로·동기화 루트 안·확인 불가가 아니어야 한다(S12). 목적지의 상위가 있어야 하고 상위 사슬을 핸들로 열어 링크가 아닌지 확인하고 쥔다(3절 9). 같은 볼륨(S10). 디버그는 TestZone 안.
4. 상위가 없거나 위 검사에 걸리면 이유와 함께 거부하고 화면이 "다른 위치에 복원"을 제안한다. 앱이 상위 폴더를 대신 만들지 않는다.
5. 같은 이름이 이미 있으면 `Conflict`를 돌려주고 화면이 세 가지를 묻는다(SPEC "복원 충돌"): 기존 것 유지하고 격리본 완전 삭제(5절 흐름과 확인 모달) / 나란히 복원(`이름 (restored)`, 그것도 있으면 `이름 (restored 2)`…) / 취소. 덮어쓰지 않는다.
6. `PickLocation`: Rust가 `IFileOpenDialog`(`FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM`)를 연다. 창은 `CoInitializeEx(COINIT_APARTMENTTHREADED)`를 한 전용 스레드에서, 앱 창을 주인으로 띄운다(Tauri 커맨드 스레드에서 바로 열면 창이 뒤에 숨거나 COM 오류가 남, eng 리뷰 A7). 테스트는 고르는 부분을 주입(`FolderPicker`)해 고른 경로에 대한 검사만 본다. 고른 폴더에 3·5를 그대로 적용하고, 격리함 루트 안은 거부한다. 고른 경로는 화면에 다시 보내지 않고 결과 문장에만 보인다.
7. DB `restoring` → 핸들 rename(`NtSetInformationFile`, `RootDirectory`=목적지 상위 핸들, D3) → 도착 확인 → `restored`, 빈 항목 폴더 지움, `action_log`.
8. 복원한 뒤 스캔 결과는 건드리지 않는다("다시 스캔하면 표에 보입니다").

### 5. 완전 삭제와 영수증(S1, S5, S8)

커맨드 `purge_items(entry_ids)`. 화면의 확인 모달(경로·크기 목록, "되돌릴 수 없습니다" 확인 체크, 기본 초점 [취소])을 거친 뒤에만 부른다.

1. 관리자 아님, DB, 격리함 확인. 상태가 `held` / `partial` / 기록 없는 항목이어야 한다. 항목 폴더가 자기 SID 폴더 안이고 사슬에 링크가 없어야 한다.
2. 시작 전 `GetDiskFreeSpaceExW`(격리함 볼륨).
3. 항목마다 `purging` → 지우기 → `deleted` 또는 `partial`. 항목마다 진행 이벤트(지운 파일 수, 남은 항목)를 보낸다(큰 폴더는 수십 초, eng 리뷰 P1). 중지는 없다(멈추면 `partial`이 되어 재시도로 이어 가면 됨).
4. **지우는 방식**: 후위 순회, 모두 핸들로.
   - 폴더는 `FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS`로 열고 그 핸들로 목록을 읽는다(`GetFileInformationByHandleEx`, 디렉터리 정보 클래스).
   - 자식은 부모 핸들 기준으로 연다(`NtCreateFile`의 `RootDirectory`, eng 리뷰 D3). 경로를 다시 만들어 열지 않으므로 지우는 중에 안쪽이 링크로 바뀌어도 밖을 지우지 않는다.
   - 리파스 포인트(정션, 심볼릭 링크, 마운트 지점, 클라우드 자리표시자)는 `FILE_FLAG_OPEN_REPARSE_POINT`로 열어 **링크 자체만** 지우고 안을 읽지 않는다(S1). 클라우드 속성 파일은 내용을 열지 않는다(S8).
   - 지우기는 `FileDispositionInfoEx`(`DELETE | POSIX_SEMANTICS | IGNORE_READONLY_ATTRIBUTE`). 지원하지 않는 볼륨이면 읽기 전용 속성을 지우고 `FileDispositionInfo`.
   - 하나가 실패해도 나머지를 계속 지운다. 실패 개수를 센다.
5. 남은 것이 있으면 `partial`, 남은 크기(목록 정보 합)를 기록하고 재시도를 제공한다(S5). 영수증에는 실측 확보량과 실패 개수만 적는다.
6. 끝난 뒤 `GetDiskFreeSpaceExW`. 영수증 행: 예상(기록한 확정 확보량 합, 없으면 최대치), 실측(차이), 실패 개수, 주의 "측정 중 다른 활동(업데이트, 페이지 파일, 동기화)이 있으면 차이가 달라질 수 있습니다". 1 GB 미만은 오차 판정에서 뺀다(설계 문서).

### 6. 안전 장치

- **관리자 실행 차단**: 시작할 때 `TokenElevation`을 보고, 관리자면 표 위 안내 줄 "관리자 권한으로 실행되어 격리·복원·완전 삭제를 막았습니다. 일반 권한으로 다시 실행하세요"를 띄운다. 세 커맨드는 매번 토큰을 다시 보고 거부한다. 매니페스트가 `asInvoker`인지 빌드 결과로 확인한다.
- **한 사용자에 앱 하나**: 시작할 때 이름 있는 뮤텍스(`Local\ClearCache-<SID>`)를 만든다. 이미 있으면 "ClearCache가 이미 실행 중입니다" 창을 띄우고 끝낸다(두 앱이 같은 DB·격리함을 동시에 바꾸지 않게). 플러그인을 더하지 않는다.
- **디버그 TestZone 제한**: 디스크를 바꾸는 모든 함수(`fsops.rs`의 rename·delete·create)가 맨 앞에서 대상과 목적지가 `C:\ClearCache_TestZone` 안인지 정규화 비교로 확인한다(`cfg!(debug_assertions)`). 거부도 기록한다. 그래서 소유자가 실제로 쓰려면 릴리스 빌드(`npm run tauri build`)가 필요하다(공개 배포가 아니므로 release gate와 무관).
- **경로**: 디스크를 바꾸는 호출은 모두 `paths::verbatim()`. 이름은 목록의 `OsString` 그대로 잇는다. 원래 경로는 `CanonPath`(긴 이름)로 기록한다(S12).
- **커맨드 인자**: 격리·복원·완전 삭제 커맨드의 인자에 경로 문자열이 없다. 테스트로 확인한다(커맨드 시그니처 표).

### 7. 화면(`DESIGN.md`를 따름)

- **선택 바 오른쪽**(M3의 빈 자리): [선택 항목 격리 (N GB)] 버튼, 안내 "격리만으로는 공간이 늘지 않습니다. 격리함에서 비워야 확보됩니다.", "격리함: X (아직 공간 차지 중)" 링크(7A). 고른 것이 없거나 계산 중·재계산 중이면 버튼은 이유와 함께 꺼진다. SPEC "4. 메인 화면" 상단 줄의 격리함 용량은 선택 바로 옮겨 고친다.
- **격리 확인**: 보통 모달 하나 "N개 항목을 격리함으로 옮깁니다. 격리함에서 복원할 수 있습니다." [옮기기] / [취소](초점). 항목마다 경고는 이미 고를 때 거쳤다.
- **진행과 결과**: 진행 줄(옮기는 중 n/N, [중지]는 다음 항목부터 멈춤), 끝나면 결과 묶음(옮김, 건너뜀과 이유). 표에서 옮긴 행은 "격리함으로 옮김"으로 보인다.
- **경고 모달**: 보통·강한 모두에 "격리는 격리함에서 복원할 수 있습니다"를 더한다(3A). Q3의 강한 경고 문장을 더한다.
- **격리함 화면**: 머리 줄에 [스캔] / [격리함 (X)] 전환. 목록: 체크, 원래 경로, 크기, 옮긴 날, 상태(보관 중 / 일부 삭제됨 · 남은 크기 / 찾을 수 없음 / 기록 없는 항목), 항목별 [복원]·[완전 삭제], 여러 개 골라 [완전 삭제]. 거부 이유는 알림 줄. 영수증 목록.
- **완전 삭제 확인**: 강한 모달 형식. 경로·크기 목록, 합계, "되돌릴 수 없습니다. 이 항목을 확인했습니다" 체크를 해야 [완전 삭제]가 켜짐, 기본 초점 [취소]. 폴더 이름 입력 방식은 쓰지 않는다(`DESIGN.md` 모달 규칙은 허용하지만 목록이 길면 쓸 수 없음).
- **복원 충돌 모달**: 세 가지 선택. **다른 위치에 복원**: 원래 위치를 쓸 수 없을 때 이유와 함께 [다른 위치 고르기].
- **7일 알림**: 앱을 열 때 7일이 지난 `held` 항목이 있으면 안내 줄 "격리한 지 7일이 지난 항목 N개(X)는 비워도 됩니다 [격리함 보기]". 자동 삭제는 없다.

## M3에서 넘어온 것

1. **`get_selection`의 세대**(M3b 감사 참고 2): 격리 버튼은 선택 상태의 세대·순번과 함께 보내므로, `get_selection`도 세대를 돌려주게 고친다.
2. **M2 허용 목록 행의 읽기 실패**(참고 3): 격리 직전 `check_item`이 하위 폴더를 못 읽으면 `Contains(Unreadable)`로 거부하므로 두 경우(M2 행, 일반 행) 모두 막힌다. 두 경우 각각의 테스트를 둔다.
3. **규칙 폴더 안의 저장소**(참고 6, Q3): 순회는 규칙 폴더 아래에서도 `.git`을 이미 `git_below`로 센다(`walk.rs:82-83`, eng 리뷰 범위 점검 1). 새 감지를 만들지 않고, 안전 규칙 폴더 행에서 이 값이 참이면 `repo_inside: Some(<가장 가까운 패키지 이름>)`을 붙인다. 선택은 자동 체크와 묶음 누름에서 이 행을 빼고(묶음 줄의 "선택 불가"가 아니라 "따로 확인 필요 K개"), 화면의 `warningFor`가 강한 경고를 돌려준다. 격리 직전 검사 5번이 스캔 뒤 생긴 `.git`을 잡는다. 규칙 밖 저장소(D9 전파)는 지금 그대로다.

## 조심할 점

- **디렉터리 rename과 열린 파일**: 안의 파일이 열려 있을 때 디렉터리 rename이 실패하는지는 그 파일을 연 공유 모드에 따라 다를 수 있다. 실패하지 않으면 앱이 쓰던 파일이 격리함으로 옮겨진다(S6 "사용 중" 판정이 무너짐). **T1 실험**에서 공유 모드 조합(삭제 공유 있음·없음, 메모리 매핑)마다 결과를 재서 기록하고, rename이 성공하는 조합은 7번(앱 실행 확인)으로 막을지 정한다.
- **상위 핸들의 공유 모드**: 상위를 삭제 공유 없이 쥐면 그 안에서 우리의 rename이 막히는지 T1에서 확인한다(막히면 상위는 바꿔치기 확인만 하고 쥐지 않는 쪽으로 바꾼다).
- **핸들 rename의 `RootDirectory`**(D3): `NtSetInformationFile(FileRenameInformationEx)`이 디렉터리·파일 이동에서 동작하는지, 다른 볼륨이면 `STATUS_NOT_SAME_DEVICE`로 실패하고 복사하지 않는지, 실패하면 아무것도 바뀌지 않는지 T1에서 확인한다. Win32 문서는 이 필드를 NULL로 두라고 하므로 Win32 함수로 바꾸지 않는다.
- **매니페스트와 DB가 어긋남**: 매니페스트는 옮기기 전에 쓰고 다시 쓰지 않는다. 상태는 DB만 갖는다. 복구는 DB 우선, DB에 없을 때만 매니페스트.
- **ACL과 TestZone**: 테스트가 만든 SID 폴더는 보호된 DACL이라 테스트 정리(`TempDir` 삭제)가 실패할 수 있다. 같은 사용자 전권이므로 지워지지만, 읽기 전용·`POSIX` 삭제가 필요한 파일이 남지 않는지 정리 단계에서 확인한다. 테스트가 끝나면 `scan-tests`가 비어 있어야 한다.
- **잠긴 파일 테스트**: 열어 둔 핸들은 테스트가 끝나기 전에 닫는다(닫지 않으면 픽스처를 못 지움).
- **진행 중 새 스캔과 체크**(eng 리뷰 D6): 격리·복원·완전 삭제 작업 중에는 새 스캔과 체크·묶음 누름·[미리 고른 것 해제]를 모두 "격리 작업 중"으로 거부한다(순회 중 스캔 거부와 같은 자리). 작업이 스캔 결과의 `targets`를 쓰고, 작업 중 표와 선택이 고정되어야 결과 묶음이 고른 것과 맞기 때문이다.
- **시간**: `check_item`은 하위 전체를 목록으로 읽는다(큰 `node_modules` 3만 파일에 약 1~2초). 20개면 수십 초일 수 있어 진행 줄과 중지가 필요하다. T9에서 잰다.
- **화면의 늦은 이벤트**: 격리 진행·결과 이벤트에도 세대와 작업 번호를 붙여 옛 작업의 이벤트를 버린다(M3b와 같은 방식).
- **영수증 숫자의 정직함**: 예상은 표시용, 실측은 여유 공간 차이다. 둘이 다르면 그대로 보여 주고 고치지 않는다.

## 미결 (eng 리뷰에서 정함)

- ~~**E1. 스캔 때 파일 ID를 어디서 얻나.**~~ 정함(eng 리뷰 D5, 2026-12-29): (가). 못 열면 그 행은 "확인 불가"로 막는다. 원래 글: 지금 순회는 `read_dir`(목록)만 쓰고 파일을 열지 않아 파일 ID가 없다. 안: (가) 정리(tidy) 뒤 선택할 수 있는 행과 Temp 구성원만 `FILE_READ_ATTRIBUTES`로 열어 `FILE_ID_INFO`를 기록(수천 번 열기, 동기화 루트·클라우드 행은 이미 막혀 있어 열지 않음), (나) 순회를 디렉터리 핸들 목록(`FileIdExtdDirectoryInfo`)으로 바꿔 모든 항목의 ID를 거저 얻음(M2 코드와 골든 테스트를 크게 바꿈), (다) 체크할 때(선택 계산) 기록. 추천은 (가): 바뀌는 곳이 작고, "스캔 때 본 그 폴더"를 그대로 고정한다.
- ~~**E2. 규칙·처리 방식 일치(S3)를 어떻게 다시 보나.**~~ 정함(eng 리뷰, SPEC S3 문구): 다시 판정해 처리 방식·등급이 하나라도 다르면 거부. 원래 글: 판정은 순회 중 상위 정보(저장소 안인지, 규칙 폴더 아래인지)를 쓴다. 안: 항목 경로와 상위를 다시 읽어 `Facts`를 만들고 `judge`를 다시 부른다. 비교는 처리 방식과 등급(덜 보수적으로 바뀌면 거부)만.
- ~~**E3. 지우기에서 자식을 부모 핸들 기준으로 열기.**~~ 정함(eng 리뷰 D3, 2026-12-28): `NtCreateFile` 부모 핸들 기준, 이동도 `NtSetInformationFile` 핸들 기준. 원래 글: `NtCreateFile`(`Wdk` 기능)을 쓰면 경로 경합이 없어진다. 위협 모델상 격리함 안은 같은 사용자만 쓸 수 있으므로 경로로 열어도 된다는 의견도 있다. 추천은 `NtCreateFile`: 지우는 코드는 앱에서 가장 위험한 코드이고 비용이 작다.
- ~~**E4. 알려진 앱 목록.**~~ T4에서 정함: 규칙 파일의 해당 규칙에 `apps`(실행 파일 이름)를 더하고 규칙 파일 버전을 올린다. 실행 중이면 멈추는 것이 맞는 앱만 넣는다(항상 떠 있는 `node.exe` 같은 이름은 넣지 않음). 원래 글: 규칙 파일에 `apps`를 더할 규칙(Ollama, Docker, JetBrains·VS Code 캐시, Discord 등)과 규칙 파일 버전 올림.
- ~~**E5. 격리 작업과 선택 계산의 동시 실행.**~~ 정함(eng 리뷰 D6, 2026-12-29): 작업 중 체크·새 스캔 거부. 원래 글: 격리 중에는 선택 계산 작업자를 멈추고 체크를 막는다(안), 아니면 따로 둔다.

## 테스트

S1~S12(SPEC M4 완료 조건 표를 그대로 테스트로):

| 규칙 | 테스트(이름 접두 `sN_`) |
| --- | --- |
| S1 | 격리된 폴더 안에 픽스처의 별도 "외부" 폴더를 가리키는 정션과 디렉터리 심볼릭 링크(만들 수 없으면 그 부분은 건너뛰고 표시), 파일 심볼릭 링크를 두고 완전 삭제 → 링크만 사라지고 외부는 그대로. 지우는 중에 안쪽 폴더를 정션으로 바꾸는 주입 훅에서도 외부가 그대로(E3). |
| S2 | 하위에 가짜 동기화 루트, `.vhdx`, 격리함 루트가 있는 폴더는 선택과 격리가 모두 거부. |
| S3 | 스캔 뒤 폴더를 정션으로 바꿈, 클라우드 속성(`attrib +O`), 안에 `.kdbx` 추가, 규칙 판정이 바뀜, 파일 ID가 바뀜(지우고 같은 이름으로 다시 만듦) → 각각 거부와 이유. |
| S4 | 격리함 경로에 SID가 들어감, SID 폴더 DACL이 사용자와 SYSTEM만(상속 끊김), 다른 SID 폴더의 항목은 목록·삭제 대상에 없음, SID 폴더가 정션이면 모든 작업 거부. |
| S5 | 파일 하나를 잠근 채 완전 삭제 → `partial`, 남은 크기 기록, 잠금 해제 후 재시도로 `deleted`. 영수증에 실패 개수. |
| S6 | 안의 파일을 연 채 격리(T1에서 정한 공유 모드들) → 아무것도 안 옮겨지고 DB 그대로, "사용 중". 접근 거부도 같음. 앱 실행 중(프로세스 목록 주입)이면 거부. |
| S7 | 가짜 동기화 루트(주입) 안의 폴더 격리 거부. 감지 소스 전부 실패(주입) → 사용자 폴더 안 거부. 격리 직전 다시 감지하는지(스캔 뒤 루트 추가) 확인. |
| S8 | 속성 판별이 세 클라우드 속성을 "열지 않음"으로. 크기 재기·지우기 경로가 그 판정을 거침(열기 함수 주입으로 열린 파일이 없음을 확인). |
| S9 | 정션 폴더와 심볼릭 링크 폴더는 선택·격리 불가. |
| S10 | 볼륨 번호가 다르면(비교 함수 주입) 거부, 복사 없음. 실제 다른 볼륨으로의 핸들 rename이 실패하는지(T1 실험, 다른 볼륨이 있을 때만). |
| S11 | `.vhdx`와 그것을 품은 폴더 격리 불가. |
| S12 | 복원 전 원래 위치가 보호 경로나 동기화 루트로 바뀌면 거부, 8.3 이름으로 고른 항목은 긴 이름으로 기록되어 원래 위치가 없어져도 비교됨, 다른 위치 고르기도 같은 검사. |

그 밖에:
- 세대가 다르면 무조건 거부되고 `action_log`에 남음(D4). 화면이 본 선택과 Rust 선택이 다르면 거부(`Changed`). 계산 중·취소된 행은 격리되지 않음(D13).
- Temp 가상 행: 구성원마다 격리, 그사이 최근이 된 구성원(열린 채 4바이트 쓰기, T5 감사 PoC F5)은 "최근에 바뀜"으로 빠지고 나머지는 옮겨짐(D10). 격리 커맨드가 `targets` 말고 경로를 만들지 않음.
- 끝 점 쌍둥이(`cache.` 옆 `cache`): 하나를 격리·복원·완전 삭제해도 쌍둥이는 그대로(집중 검토). MAX_PATH를 넘는 경로, 짝 없는 서로게이트 이름.
- 검사와 이동 사이 바꿔치기(주입 훅으로 상위를 정션으로 바꿈) → 거부, 아무것도 안 옮겨짐(1차 감사 4).
- 이동 도중 꺼짐: rename 직후·DB 갱신 전에 멈추는 주입 훅 → 다음 시작의 맞추기가 `held`로. 반대로 rename 전에 멈춤 → 행이 지워지고 원래 위치 그대로. DB 삭제 → 매니페스트로 되살림.
- rename 성공 뒤 DB 갱신 실패(eng 리뷰 A6): `Store` 쓰기 실패 주입 → 남은 항목을 멈추고 그 자리에서 맞추기, 옮긴 항목이 격리함 목록에 남음(`a6_db_update_failure_stops_and_reconciles`).
- 이름이 `manifest.json`인 Temp 구성원도 옮겨짐(eng 리뷰 A5, `a5_item_named_manifest_json_moves`).
- DB를 열 수 없음(잠긴 파일, 깨진 파일) → 모두 거부, 깨진 파일은 옆으로 옮기고 새로 만듦.
- 관리자 토큰(주입) → 세 커맨드 거부. 디버그 빌드에서 TestZone 밖 대상·목적지 거부.
- 복원 충돌 세 가지, `이름 (restored 2)` 번호, 상위가 없으면 거부하고 다른 위치 제안.
- 완전 삭제: 읽기 전용 파일, 숨김·시스템 속성, 깊은 폴더(깊이 480, M3b M-4처럼 스택을 쓰지 않음), 빈 폴더.
- `node_modules` 안의 `.git`(Q3): 자동 체크·묶음 누름에서 빠짐, 강한 경고, 스캔 뒤 생긴 `.git`은 격리 직전 거부.
- M2 허용 목록 행과 일반 행이 스캔 뒤 하위 폴더를 못 읽으면 둘 다 격리 거부.
- 커맨드 시그니처 표: 격리·복원·완전 삭제 커맨드 인자에 경로 문자열 없음.
- 화면: 선택 바 버튼과 꺼짐 이유, 격리 확인 모달, 진행·결과, 격리함 목록 상태 문장, 완전 삭제 모달(체크 전 꺼짐, 초점), 복원 충돌, 7일 알림, 관리자 안내 줄.

## Implementation Tasks

추정은 (사람 / CC). 작업마다 커밋하고, 디스크를 바꾸는 코드는 T1의 실험 결과를 먼저 기록한 뒤 쓴다.

- [x] **T0 (P1, ~1일 / ~40분)** — 등록하지 않는 동기화 도구 조사(2차 감사 B2): 네이버 MYBOX, Google Drive(미러), Dropbox, Synology Drive, Syncthing, MEGA. 이 PC에서 설치·등록 여부와 설정 파일 위치를 확인하고, 제품마다 감지 방법(표식 파일, 설정 파일의 폴더 목록, 레지스트리)을 정리해 `SyncRootSource`로 붙인다. 표식 파일은 순회가 보고 `SyncRoot`로 올린다. 테스트: 표식·설정 파일 픽스처, 실패는 그 소스의 실패.
- [x] **T1 (P1, ~1일 / ~40분)** — `fsops.rs`와 실험: 핸들 열기, `FILE_ID_INFO`, 상위 사슬, 핸들 rename(`RootDirectory`), 핸들 지우기, SDDL ACL, `GetDiskFreeSpaceExW`. 실험 기록(이 문서 "T1 실험 기록"): 공유 모드별 디렉터리 rename, 상위 핸들 공유 모드, 다른 볼륨 rename, POSIX 지우기. 디버그 TestZone 제한을 여기서 건다.
- [x] **T2 (P1, ~1일 / ~30분)** — `store.rs`: `rusqlite`, 스키마·버전, 세 테이블, 먼저 기록, 맞추기, 깨진 DB 처리, 매니페스트 되살리기. `guard.rs`의 격리함 부분: 루트·SID 폴더·ACL 확인(S4), 디버그 TestZone 제한. 루트 설정 값을 `policy.rs`·`protect.rs`에 연결.
- [x] **T3 (P1, ~1일 / ~40분)** — 스캔 쪽 준비("T3 기록"): 정리 뒤 선택할 수 있는 행과 Temp 구성원의 파일 ID 기록(D5, 못 열면 "확인 불가"로 막음, 비용 측정), `repo_inside`(Q3, `git_below`에서; 순회의 기존 `contains_repo`와 다른 값)와 선택의 처리, `get_selection` 세대, `ScanResult::snapshot(id)`(`targets` 옆, 격리 직전 `check_item`의 `ItemSnapshot`을 선택과 같은 정보로 만듦, 범위 점검 2), `Blocked::Quarantined`, 격리 작업 중 새 스캔·체크·묶음 누름·[미리 고른 것 해제] 거부(D6).
- [x] **T4 (P1, ~1.5일 / ~50분)** — 격리 흐름(3절): 관문, 항목별 검사 1~13, Temp 구성원, 앱 실행 확인(`mod.rs`, E4), 진행·결과 이벤트, 취소. 테스트 S2·S3·S6·S7·S9·S10·S11, D4·D10·D13, 바꿔치기, 꺼짐 복구, 쌍둥이.
- [x] **T5 (P1, ~1일 / ~40분)** — 복원(4절): S12, 충돌 세 가지, `PickLocation`(`IFileOpenDialog`). 테스트 S12, 충돌, 상위 없음.
- [ ] **T6 (P1, ~1일 / ~40분)** — 완전 삭제와 영수증(5절): 핸들 후위 순회(E3), 일부 삭제·재시도, 영수증. 테스트 S1·S5·S8, 읽기 전용·깊은 폴더.
- [ ] **T7 (P1, ~0.5일 / ~20분)** — `guard.rs`의 관리자 토큰·뮤텍스와 커맨드·이벤트(`commands.rs`), 커맨드 시그니처 표 테스트, 시작할 때 맞추기와 7일 확인.
- [ ] **T8 (P1, ~1.5일 / ~50분)** — 화면(7절): 선택 바, 격리 확인·진행·결과, 격리함 화면, 완전 삭제·복원 충돌 모달, 다른 위치, 7일 알림, 관리자 안내 줄, 경고 모달 문구. 화면 테스트.
- [ ] **T9 (P1, ~0.5일 / ~30분)** — 검증: 디버그 빌드로 TestZone 폴더 격리 → 복원 → 다시 격리 → 완전 삭제(소유자 화면 확인), 열린 파일 "사용 중", TestZone 밖 거부. 큰 `node_modules` 20개 격리 시간. 릴리스 빌드로 소유자 PC의 실제 캐시 하나를 격리·복원(소유자가 고름). 기록은 "T9 검증 기록".
- [ ] **T10 (P2, ~0.5일 / ~20분)** — SPEC v1.13(격리함 위치의 디버그 루트, 테이블, 복원 커맨드의 id, 선택 바의 격리함 용량, 상단 줄 고침, Q3), 설계 문서, `m3-rules.md` "남은 할 일" 정리. 그다음 감사 세션.

## T0 조사 기록 (2026-12-29)

**이 PC.** 여섯 도구 모두 설치되어 있지 않다. 앱 데이터 폴더(`%LOCALAPPDATA%`·`%APPDATA%` 아래 Dropbox, Google\DriveFS, SynologyDrive, Syncthing, Mega Limited, NAVER\MYBOX), 실행 중인 프로세스, 설치 목록(Uninstall 키)을 봤다. NAVER 폴더에는 MYBOX가 아닌 다른 네이버 앱만 있다. SyncRootManager 키는 있지만 등록된 제공자가 없다. 그래서 아래 감지 방법은 공개 문서와 각 도구의 알려진 동작에 근거하고, 실제 설치본으로는 확인하지 않았다.

| 도구 | 설정 파일(소스) | 표식(순회·`check_item`) | 근거와 남은 것 |
|---|---|---|---|
| Dropbox | `%APPDATA%\Dropbox\info.json`, `%LOCALAPPDATA%\Dropbox\info.json`: 계정마다 `path` | `.dropbox`(파일), `.dropbox.cache` | Dropbox 도움말 "locate dropbox folder"가 두 위치와 `path` 필드를 적어 둠. |
| Syncthing | `%LOCALAPPDATA%\Syncthing\config.xml`: `<folder path>`(`<defaults>` 안은 제외, `~`는 사용자 폴더) | `.stfolder` | Syncthing 설정 문서(기본 위치, `markerName` 기본값). `--home`으로 옮긴 설정은 못 읽고 표식이 맡는다. |
| Synology Drive Client | 없음(폴더 목록이 SQLite) | `.SynologyWorkingDirectory` | 공식 문서에서 확인 못 함. 알려진 동작에 근거. |
| MEGA 데스크톱 앱 | 없음(`MEGAsync.cfg`는 값이 base64) | `.debris` | 공식 문서에서 확인 못 함. 알려진 동작에 근거. |
| Google Drive(미러) | 없음(미러 위치는 앱 설정 안, 레지스트리에 없음) | `.tmp.drivedownload`, `.tmp.driveupload` | Google 관리자 문서에 미러 위치 키가 없음. 표식은 알려진 동작에 근거. 스트리밍 모드는 다른 드라이브라 Q1에서 막힌다. |
| 네이버 MYBOX | 확인 못 함 | 확인 못 함 | 공식 도움말 없음. 탐색기 3.0의 스마트 동기화가 Cloud Files API를 쓰면 SyncRootManager로 잡히고, 클라우드 전용 파일은 기존 `CloudFile` 보호가 막는다. 폴더 동기화(2.0)의 표식은 모른다. |

**만든 것.**
- `syncroots.rs`: `Dropbox`·`Syncthing` 소스(파일이 없으면 0개, 읽기·해석 실패는 그 소스의 실패), `MARKERS`, `has_marker`, `marked_ancestor`, `SyncRootDetection::add_marker_roots`("markers" 줄로 기록, `all_failed`는 풀지 않음).
- 순회: 목록을 다 읽은 뒤 표식이 있으면 그 폴더와 아래 전체에 `Self_(SyncRoot)`. 스캔 시작 폴더 위도 본다(확인 실패는 표식 있음으로 침). 찾은 루트는 `walk_phase`가 감지 결과에 더해, 계산(파일을 열지 않음)·선택·요약이 같은 값을 쓴다.
- `check_item`: 항목 위 폴더의 표식은 `Self_(SyncRoot)`, 항목 안의 표식은 `Contains(SyncRoot)`로 거부. 위 폴더를 확인하지 못하면 `ProtectionUnresolved`로 거부.
- 테스트: 설정 파일 해석(계정 여럿, path 없음, 깨진 JSON, `<defaults>`, 엔터티), 소스(없음·있음·깨짐·환경 변수 없음), 표식 찾기(대소문자, 위 폴더), 감지 합치기, 순회 표시와 계산 제외, 스캔 시작 폴더 위 표식, 규칙 폴더 막힘, `check_item` 거부.

**남은 위험.** 표식도 설정 파일도 없는 도구(MYBOX 폴더 동기화, 이름을 바꾼 Syncthing 표식)의 폴더는 여전히 "모름"으로 고를 수 있다. 격리는 되돌릴 수 있고, 완전 삭제 전에 확인 모달이 있다.

## T1 실험 기록 (2026-12-29)

이 PC(Windows 11 Pro 26300, C: NTFS, 관리자 아님)의 TestZone 안에서 쟀다. 결과마다 `fsops_tests.rs`의 테스트가 단언하므로, Windows 동작이 바뀌면 테스트가 깨진다.

| 실험 | 결과 | 테스트 |
|---|---|---|
| 폴더 이동, 안의 파일을 다른 프로그램이 R\|W(삭제 공유 없음)로 연 채 | 거부, `0xC0000022`(접근 거부) → `InUse` | `t1_exp_dir_rename_with_open_file_inside` |
| 같은데 R\|W\|D(삭제 공유 있음) | 거부, `0xC0000022` | 〃 |
| 같은데 읽기 전용(공유 R) | 거부, `0xC0000022` | 〃 |
| 안의 하위 폴더 핸들을 연 채 | 거부, `0xC0000022` | 〃 |
| 안의 파일을 R\|W\|D로 열어 메모리 매핑한 채 | 거부, `0xC0000022` | 〃 |
| 실패한 폴더 이동 뒤 | 원래 자리 그대로, 격리 폴더는 비어 있음 | `t1_exp_failed_rename_changes_nothing` |
| 파일 하나 이동, 다른 프로그램이 R\|W로 연 채 | 이동용 열기(`DELETE`)가 `0xC0000043`(공유 위반) → `InUse` | `t1_exp_file_rename_while_open` |
| 같은데 R\|W\|D | **이동 성공**, 그 프로그램은 옮겨진 파일에 계속 쓴다 | 〃 |
| 항목의 상위 폴더를 사슬이 삭제 공유 없이 쥔 채 이동 | 성공. 상위를 쥐어도 우리 이동은 막히지 않는다 | `t1_exp_rename_with_source_parent_chain_held` |
| 목적지 핸들이 속성 읽기·통과 권한만 가진 채 이동 | 성공. 목적지 핸들에 `FILE_ADD_*` 권한이 없어도 된다 | `t1_exp_rename_into_folder_opened_for_attributes_only` |
| 사슬이 쥔 폴더를 다른 쪽이 rename | 거부 | `t1_held_chain_blocks_renaming_its_folders` |
| 같은 이름이 이미 있는 곳으로 이동 | `NameCollision`, 양쪽 그대로 | `t1_rename_never_replaces` |
| 이동 뒤 핸들 | 같은 파일 ID를 가리킨다 | `t1_rename_moves_a_folder_and_a_file_keeping_identity` |
| 만든 격리 폴더 핸들(`DELETE`, 삭제 공유 없음)을 쥔 채 그 폴더로 사슬 열기 | `0xC0000043` → `InUse`. 핸들을 닫으면 열린다 | 〃 |
| 지우기, 다른 프로그램이 파일을 R\|W\|D로 연 채 | 파일과 폴더가 바로 사라짐(POSIX 지우기가 쓰임) | `t1_exp_posix_delete_frees_the_name_while_a_reader_has_it_open` |
| 지우기, 읽기 전용 파일·정션·300단계(MAX_PATH 넘음) | 모두 지움. 정션은 링크만 지우고 대상은 남음 | `t1_delete_tree_*` |
| 지우기, 잠긴 항목이 있을 때 | 나머지는 지우고 못 지운 개수·크기를 셈, 다시 하면 끝남 | `t1_delete_tree_counts_what_it_could_not_remove_and_goes_on` |
| 목록 이름 | 한글, 끝 점·공백, 짝 없는 서로게이트(`x\uD800y`)를 바꾸지 않고 그대로 | `t1_list_keeps_names_exactly` |

**정한 것.**
- 폴더 안에 열린 핸들이 하나라도 있으면 폴더 이동은 공유 모드와 상관없이 실패한다. 반쯤 옮겨지는 일은 없고, S6 "사용 중"은 이 실패로 판정된다. 접근 거부(`0xC0000022`)는 진짜 권한 부족과 구별되지 않아 둘 다 `InUse`로 묶는다. 어느 쪽이든 아무것도 바뀌지 않으므로 거부로 충분하다.
- 파일 하나는 삭제 공유로 열려 있으면 옮겨진다(쓰던 프로그램이 격리함 안의 파일에 계속 씀). 이 경우는 4절 7번(앱 실행 확인)이 막는다. 7번이 놓친 프로그램이 쓰던 파일은 복원으로 되돌릴 수 있다.
- 상위 사슬은 그대로 쥔다(우리 이동을 막지 않음). 목적지는 사슬 핸들로 충분하다.
- 만든 격리 폴더 핸들은 `DELETE`를 가져 실패 시 그 핸들로 지울 수 있다. 쥔 동안 같은 폴더를 사슬로 다시 열 수 없으므로, T4는 만든 핸들을 그대로 쓴다.
- `hold_chain`은 열기 전에 경로의 모든 이름을 검사한다(`C:\a\..\b`는 디스크를 건드리지 않고 `BadName`).

**하지 않은 것.** 다른 볼륨으로의 핸들 rename(`STATUS_NOT_SAME_DEVICE` 확인)은 하지 않았다. 다른 볼륨에 쓰려면 TestZone 밖에 써야 해서 규칙에 어긋난다. 이동 전 볼륨 번호 비교(4절 6번, S10 테스트는 비교 함수 주입)와 Q1(다른 드라이브는 선택에서 막음)이 이 경우를 맡는다. `FileRenameInformationEx`가 없는 옛 Windows에서의 대체 경로와 예전 방식 지우기 대체 경로도 이 PC에서는 타지 않아 재지 못했다.

## T2 기록 (2026-12-29)

**만든 것.** `store.rs`(SQLite 기록, 상태 전이, 로그, 영수증, 매니페스트, 맞추기), `guard.rs`의 격리함 폴더(`open_user_folder`, `judge_user_folder`, 날짜 폴더), `fsops.rs`의 도우미(`hold_dir_in`, `create_file_in`, `read_file_in`, `set_protected_dacl`, `tree_bytes`), `policy::quarantine_root`와 `policy.rs`·`protect.rs` 연결. 의존성 `rusqlite 0.44`(`bundled`).

**계획과 달라진 것.**
- **순서**: 항목 폴더 이름이 DB id이므로 `moving` 행을 **먼저** 써서 id를 얻고, 그다음 항목 폴더와 매니페스트를 만든다(2절 "먼저 기록"과 3절 10번의 순서를 고침). 행만 있고 폴더가 없으면 맞추기가 "옮기기 전에 멈춤"으로 행을 지운다.
- **스키마**:
  - `container_path` 대신 `day` 열을 둔다. 항목 폴더는 `<SID 폴더>\<day>\<id>`로 계산하므로 기록이 격리함 밖을 가리킬 수 없다.
  - `volume_serial` 열은 없다. `file_id`(`<볼륨>:<ID>`)가 볼륨 번호를 품는다.
  - `restore_path` 열을 더한다. 복원 중 꺼지면 맞추기가 복원 위치를 확인하는 데 쓴다.
  - 상태 `orphan`("기록 없는 항목": 매니페스트도 없는 항목 폴더, 완전 삭제만 됨)을 더한다.
  - `action_log.result`는 `ok`·`refused`·`failed`·`partial` 넷이다.
  - `CHECK` 제약으로 상태·동작 값을 막는다.
- **이름**: 경로와 이름은 TEXT다. 유니코드가 아닌 이름(짝 없는 서로게이트)은 기록할 수 없으므로 T4가 "이름을 기록할 수 없음"으로 거부한다. 기록 없이 옮기지 않는다는 원칙을 따른다.
- **깨진 DB**:
  - 옆으로 옮기는 경우: SQLite가 `NotADatabase`·`DatabaseCorrupt`를 내거나, `quick_check`가 실패하거나, 우리 표가 아닌 표가 있을 때. 남은 저널도 같이 옮긴다.
  - 거부만 하고 그대로 두는 경우: 잠김, 권한, 입출력 오류, 그리고 더 새 스키마.
  - 저널 모드는 기본(DELETE)이고 `synchronous=FULL`이다. 커밋한 기록은 이동 전에 디스크에 있다.
  - SQLite는 열 때 해석할 수 없는 저널을 스스로 지운다(실험으로 확인).
- **격리함 폴더(S4)**:
  - 루트는 상속 ACL을 그대로 쓰고, SID 폴더에는 보호 DACL을 건다.
  - 비교는 `P` 플래그와 두 ACE로 한다(순서와 `AI`는 무관). 소유자가 다르면 모두 거부하고, DACL만 다르면 다시 걸고 다시 확인한다.
  - 볼륨 루트부터 SID 폴더까지 모든 폴더를 삭제 공유 없이 쥔다. 링크가 하나라도 있으면 거부한다.
  - 날짜 폴더 이름은 `YYYY-MM-DD`만 받는다.
  - 디버그 빌드는 루트가 TestZone 밖이면 아무것도 만들기 전에 거부한다.
- **루트 연결**:
  - `policy::quarantine_root`: 디버그는 `C:\ClearCache_TestZone\ClearCache_Quarantine`, 릴리스는 Windows 폴더가 있는 드라이브의 `\ClearCache_Quarantine`.
  - 순회는 이 경로를 어디서 만나든 건너뛴다.
  - `protect`는 루트 안을 `Self_(Quarantine)`로, 루트를 품은 폴더를 `Contains(Quarantine)`로 막는다. 드라이브 루트는 기존 `DriveRoot` 이유로 막는다.
  - 이름 비교는 그대로 둔다.
- **맞추기**: 확인하지 못한 항목은 바꾸지 않고 `action_log`에 `failed`로 남긴다. 항목 폴더를 쥔 채 지우지 않는다(쥐고 있으면 삭제가 막힘). 두 번 돌려도 더 바뀌는 것이 없다.
- **T1 버그 수정**: 한 글자 이름의 이동이 `0xC0000004`(길이 불일치)로 실패했다. rename 버퍼를 구조체 크기보다 작게 만들지 않도록 고쳤고, T1 테스트에 한 글자 이름을 더했다.

**테스트**:
- DB 파일: 새로 만듦·다시 열기, 더 새 스키마, 깨진 파일, 다른 표, 잠긴 파일.
- 기록: id 다시 쓰지 않음, 상태 전이 거부, 로그·영수증.
- 매니페스트: 다시 쓰지 않음, id 불일치.
- 맞추기: 이동의 각 단계(폴더 전·rename 전·rename 뒤), 어디에도 없음, 복원 전·후, 완전 삭제 일부·전부, 보관 중 사라짐, DB 잃음→매니페스트로 되살림, 매니페스트 없음→기록 없는 항목, 두 번 돌리기.
- S4: 판정 표, SID·보호 DACL, DACL 다시 걸기, 링크 세 곳, TestZone 밖, 날짜 폴더.
- 루트 연결: 순회 건너뜀, 보호 판정.

테스트 픽스처는 DB와 쥔 핸들을 먼저 닫아야 지워진다. 처음에는 순서가 틀려 44개가 남았고, 고친 뒤 `scan-tests`가 비는 것을 확인했다.

## T3 기록 (2026-12-29)

**만든 것.**
- **파일 ID(D5)**:
  - `fsops::look_at`: 경로를 `\??\C:\…` 한 번으로 열고(속성 읽기, 전부 공유) 끝의 링크는 따라가지 않는다.
  - `walk_phase`가 정리 뒤 막히지 않은 폴더·파일 행과, 막히지 않은 Temp 가상 행의 구성원을 병렬로 연다. 결과는 `ScanResult.file_ids`(행 id → `FileId`)와 `TempMembers.file_ids`.
  - 행이 열리지 않거나, 링크가 되었거나, 폴더·파일 종류가 바뀌었으면 `Blocked::Unidentified`("확인 불가")로 막는다. 그 바이트는 열의 "선택 불가"로 옮긴다(`tree::block_rows`).
  - 걸린 시간은 `ScanSummary.file_id_ms`와 스캔 로그의 `file_id_ms=`.
- **`repo_inside`(Q3)**:
  - 순회의 `git_below: bool`을 `git_at: Option<PathBuf>`(`.git`이 있는 가장 얕은 폴더)로 바꿨다.
  - 정리 단계에서, `repo_root`도 `contains_repo`도 아닌 폴더 행에 `git_at`이 있으면 `repo_inside`를 붙인다. 판정은 바꾸지 않는다.
- **선택**:
  - 자동 체크와 묶음 누름은 `repo_inside` 행을 건너뛴다. 묶음 줄에 "따로 확인 필요 K개"(`GroupView.review`)를 보인다.
  - 묶음에 남은 것이 그런 행뿐이면 `Refusal::GroupNeedsReview{count}`로 거부한다.
  - 직접 누르면 강한 경고를 거쳐 고를 수 있다. `warningFor`가 `strong`을 돌려주고, 모달은 "안에 git 저장소가 있습니다: <위치>"를 보인다.
- **`get_selection` 세대**: `selection::shown`이 `{generation, view}`(`ShownSelection`)를 돌려준다.
- **`ScanResult::snapshot(id)`**: `targets`와 같은 대상에 `ItemSnapshot`, 파일 ID, 스캔 때 크기를 붙인다.
  - 폴더·파일 행: 판정의 보호 정보, `below_stop_folder: false`.
  - Temp 구성원: 구성원의 `is_dir`, `below_stop_folder: true`.
- **`Blocked::Quarantined`**: `ScanResult::mark_quarantined`과 함께 만들었다. T4가 쓴다.
- **D6**:
  - `ScanSession::begin_job()`이 `JobGuard`를 돌려준다. 작업 중에는 `try_begin`이 "격리 작업 중입니다"로, 선택 변경(누름, 묶음 누름, [미리 고른 것 해제])이 `Refusal::JobRunning`으로 거부된다.
  - 작업 플래그는 선택 잠금 아래에서 세우고, 선택 변경도 같은 잠금 아래에서 플래그를 본다. 순회 중에는 작업 시작을 거부한다.

**계획과 달라진 것.**
- **`repo_inside`의 값**: "가장 가까운 패키지 이름" 대신, 행에서 `.git`이 있는 폴더까지의 상대 경로다(`pkg`, `node_modules\dep`; 행 자신이면 행 이름).
- **`repo_inside`가 붙는 행**: 안전 규칙 폴더 행만이 아니라, 판정이 저장소를 보지 못한 모든 폴더 행이다(그 위의 일반 폴더도 포함). 일반 폴더는 대개 이미 "모름"으로 막혀 있어 화면 차이는 없다.
- **`get_selection` 세대**: `SelectionView`에 `generation` 필드를 넣지 않았다. 이벤트는 세대를 뷰 옆에 이미 싣는다(`ScanEvent`의 flatten). 뷰에도 넣으면 JSON 키가 겹친다. 그래서 커맨드 응답만 `{generation, view}`로 바꿨다. 화면의 `ShownSelection`과 같은 모양이다.
- **Temp 구성원의 ID 실패**: 행 전체를 막지 않고 그 구성원만 ID 없이 둔다. 격리는 그 구성원을 건너뛴다(T4). Temp에는 쓰는 중인 파일이 흔해서, 행 전체를 막으면 Temp를 거의 고를 수 없다.
- **작업 시작 때의 선택 계산**: 멈추거나 취소하는 일은 T4 관문이 맡는다. 관문은 계산 중인 행이 없을 때만 시작한다.

**비용.** `bench-node-modules-3000`(릴리스 빌드, 3회): 행 3002개 중 3000개를 열어 44~51ms. 순회 약 515ms의 약 9%다. T9에서 실제 PC로 다시 잰다(`m4_t3_bench_file_id_cost`, `--ignored`).

**테스트.**
- 스캔(`scan::tests::m4_t3`): `repo_inside` 위치·가장 얕은 것·워크트리 `.git` 파일·저장소 폴더는 없음, 선택할 수 있는 행마다 ID(막힌 행은 열지 않음), `snapshot`, `mark_quarantined`, Temp 구성원 ID·종류, 링크·종류 바뀜·없음은 ID 없음, `block_rows`는 바이트를 한 번만 옮김.
- `look_at`(`fsops_tests`): 사슬로 연 것과 같은 ID, 정션은 따라가지 않음, 드라이브 루트, `\\?\` 경로, 잘못된 경로.
- 선택(`selection::tests::m4_t3`): 자동 체크·묶음 누름에서 빠짐과 직접 누르기, 저장소 행뿐인 묶음 거부, 작업 중 거부(누름·묶음·해제·새 스캔)와 순회 중 작업 거부, `shown`의 세대.
- 화면: `warningFor`, 묶음 줄, 거부 문구, 모달 문구.

## T4 기록 (2026-12-29)

**만든 것.**
- **격리 작업** `quarantine::quarantine(session, env, req, cancel, on_item)`(`quarantine/mod.rs`):
  - 관문 1~5(3절) → 행마다 항목별 검사 → 먼저 기록 → 핸들 rename → 도착 확인 → `held`·`action_log`.
  - 결과는 `Report`: 항목마다 `Moved` 또는 `Skipped{이유}`, 옮긴 행, 확정 확보량 합, 최대치(Temp 구성원), 멈춘 이유(A6), 취소 여부.
  - 진행은 `on_item` 콜백으로 항목마다 알린다. 취소는 항목 사이에서 본다. 커맨드·이벤트 연결은 T7이 한다.
- **주입(`Env`)**: 격리함 루트, DB 경로, 규칙, 새 `ProtectContext`를 만드는 함수(S7), 프로세스 목록(S6), 볼륨 비교(S10), 시험용 훅(`Point` 4곳, `Flow::Crash`·`FailStore`). `Env::system()`이 실제 값이다.
- **선택 쪽**:
  - `selection::claim_for_quarantine`: 작업 플래그를 쥔 채 `ids`가 선택됨 행과 정확히 같고 `seq`가 최신인지 본다. 행마다 보관된 확정 확보량을 돌려준다.
  - `selection::quarantined`: 옮긴 행과 그 아래 행을 결과와 선택 모두에서 `Blocked::Quarantined`로 바꾸고 선택에서 뺀다. 보기를 보내고, 합계에 재계산이 필요하면 작업자를 띄운다.
- **판정 다시(검사 4)**:
  - `ancestry`: 스캔 루트부터 항목의 상위까지 폴더를 다시 읽는다. 순회와 같은 방식으로 규칙(옆 파일), 설치 루트·멈춤 규칙 폴더 아래의 규칙 없음, 저장소 안, 물려받는 규칙을 다시 구한다. 위에 멈춤 규칙 폴더가 생겼으면 "판정"으로 거부한다.
  - `protect::check_item_facts`: `check_item`과 같은 순회에서 `SubtreeFacts`(저장소 여부 셋, 메일 파일 바이트, 전체 바이트, 최근 시각)를 모은다. `check_item`은 이것을 감싼다.
  - `verdict_now`가 `tidy` 1단계와 같은 `Facts`로 `judge`를 부른다. Temp 행은 가상 행처럼 규칙만으로 판정한다.
- **앱 실행 확인(S6)**: `Rule.apps`(`#[serde(default)]`)를 더했다. `ollama-models`에 `ollama.exe`, `ollama app.exe`를 넣고 규칙 버전을 3으로 올렸다. 목록은 Toolhelp 스냅숏(`running_programs`)에서 대소문자 무시로 비교한다. 앱 목록이 있는 규칙만 목록을 얻는다.
- **그 밖**: `fsops::touch`(핸들로 만든·쓴 시각), `Store`의 시험용 쓰기 실패(`fail_transitions`).

**계획과 달라진 것.**
- **검사 순서**: 핸들 고정(9)을 맨 앞(TestZone 확인 바로 뒤)으로 옮겼다. 상위 사슬과 항목을 쥔 뒤에 `check_item`·판정·볼륨·앱·Temp 시각을 본다. 그래야 모든 검사가 실제로 옮길 대상을 본다.
- **판정 비교**: 등급·처리 방식에 더해 규칙 id도 같아야 한다(더 엄격한 쪽).
- **계산 중**: 행 계산, 합계 재계산, M2 중 하나라도 돌고 있으면 작업 전체를 `ClaimError::Calculating`으로 거부한다(T3 기록대로).
- **거부 기록**: 관리자 토큰 거부는 `action_log`에 쓰지 않는다. 관리자 프로세스가 DB 파일을 만들면 사용자 것이 아니게 되기 때문이다. 나머지 관문 거부(세대, 선택, 격리함 폴더, 다른 작업 중)는 기록한다.
- **A6**: 이동 뒤 `held` 갱신, 로그, 취소한 이동의 행 지우기 중 하나라도 실패하면 남은 항목은 `Stopped`가 된다. 작업 끝에서 맞추기를 한 번 돌리고 결과를 `Report.reconciled`에 담는다. 옮겨진 항목은 "옮김"으로 보고한다.
- **크기**: `size_logical`은 지금 잰 값이다(`check_item` 순회의 파일 바이트 합). `size_exclusive`는 폴더 행이면 선택이 보관한 확정 확보량이고, Temp 구성원이면 없다. 그래서 결과의 예상 확보량은 확정 합과 최대치(구성원 크기 합)로 나뉜다.
- **도착 확인 실패**: 핸들로 원래 상위에 되돌리고 행·폴더·매니페스트를 지운 뒤 "스캔 뒤 바뀜: 도착 확인"으로 보고한다. 되돌리기도 실패하면 `moving`으로 두고 작업을 멈춘다(맞추기가 찾음).
- **T1 버그**: `fsops::final_path`가 `\\?\`를 떼지 못하고 있었다(`Path::strip_prefix`는 구성요소 단위라 `\\?\C:`에 맞지 않음). 문자열로 떼도록 고쳤다. 원래 경로 기록이 이 값을 쓴다.

**테스트**(`quarantine/quarantine_tests.rs`, 실제 스캔·선택 뒤 작업 26개):
- 이동과 기록: `held`, 같은 파일 ID, 원래 경로(긴 이름, `\\?\` 없음), 지금 잰 크기, 로그, 행이 "격리함으로 옮김"이 되어 다시 못 고름.
- D10·A5: Temp 구성원마다 옮김, 스캔 뒤 쓴 구성원은 "최근에 바뀜", `manifest.json` 구성원도 옮김.
- 관문: 다른 세대(D4, 기록됨), 다른 행·중복 id·늦은 보기(`Changed`), 계산 중(D13), 다른 작업 중.
- S3: 정션으로 바꿈, 클라우드 속성, `.kdbx` 추가, 판정 바뀜(`package.json` 지움, 위에 `.git` 생김), 지우고 다시 만듦(파일 ID). S11: `.vhdx` 추가. Q3: 규칙 폴더 안에 `.git`이 생김.
- S6: 안의 파일이 열려 있으면 "사용 중"이고 아무것도 안 남음, 규칙의 앱 실행 중, 목록 실패, 앱 목록 없는 규칙은 목록을 묻지 않음.
- S7: 격리 직전 감지에서 생긴 동기화 루트, 감지 소스 전부 실패. S10: 다른 볼륨.
- 바꿔치기: 고정 전에 상위를 정션으로 바꾸면 거부, 고정 뒤에는 상위 이름 바꾸기가 실패함.
- 꺼짐: rename 전에 멈추면 맞추기가 행을 지우고 원래 자리 그대로, rename 뒤에 멈추면 `held`.
- A6: 첫 항목 뒤 기록 실패 → 다음 항목 `Stopped`, 맞추기로 `held`.
- 취소, 끝 점 쌍둥이(`npm-cache.`은 그대로), 진행 콜백.
- S9(링크 행)는 스캔이 링크를 행으로 만들지 않고, 위 정션 테스트가 같은 경로를 본다. S2(하위의 동기화 루트·가상 디스크)는 선택 쪽 기존 테스트와 위 `.vhdx`·동기화 루트 테스트가 본다.

## T5 기록 (2026-12-29)

**만든 것.**
- **복원** `restore::restore(session, env, entry_id, how, picker)`(`quarantine/restore.rs`). 기록 id만 받고 스캔 세대는 받지 않는다(D4). 순서:
  1. 관문: 관리자 아님, DB, 격리함 폴더, 상태가 `held`.
  2. `PickLocation`이면 폴더 선택 창을 연다.
  3. 작업 플래그를 세우고 기록을 다시 읽는다.
  4. 항목 폴더 안의 항목을 핸들로 연다. 링크가 아니고, 종류와 파일 ID가 기록과 같아야 한다.
  5. 목적지를 검사한다(S12): TestZone, 격리함 루트 밖, 새 `ProtectContext`로 보호 경로·동기화 루트(설정과 표식)·감지 실패·확인 불가가 아님, 상위 사슬을 핸들로 쥠(링크 아님), 같은 볼륨(S10), 이름 비어 있음.
  6. `restoring`(목적지 기록) → 핸들 rename(목적지 상위 핸들, 덮어쓰지 않음) → 도착 확인 → `restored` → 빈 항목 폴더·매니페스트 지움 → `action_log`.
- **`How`**: `Original` / `SideBySide` / `PickLocation`.
- **오류 `RestoreError`**: `Refused`(관문), `NotFound`, `NotHeld`, `ItemChanged`, `Destination{why, offer_pick}`, `Conflict{name}`, `Cancelled`, `InUse`, `Failed`. 닫은 선택 창 말고는 모두 `action_log`에 `refused`/`failed`로 남긴다(`복원 #id`).
- **다른 위치(Q2)**: `FolderPicker` 주입. 실제 창은 `DialogPicker`다. 전용 스레드에서 `CoInitializeEx(COINIT_APARTMENTTHREADED)` → `IFileOpenDialog`(`FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM`)를 앱 창(`owner`)을 주인으로 연다(A7). 고른 경로는 결과(`Restored.path`)에만 실린다.

**계획과 달라진 것.**
- **"기존 것 유지하고 격리본 완전 삭제"**: 복원이 아니라 그 기록의 완전 삭제다. 그래서 `How`에 넣지 않았다. T7이 확인 모달 뒤 완전 삭제(T6)로 잇는다.
- **선택 창을 여는 때**: 작업 플래그를 세우기 전이다. 창이 오래 열려 있어도 스캔이 막히지 않는다. 고른 뒤 플래그를 세우고 기록을 다시 읽는다.
- **고른 위치에 같은 이름이 있을 때**: `Conflict`를 돌려주지 않고 바로 나란히 복원한다. 사용자가 새 위치를 직접 골랐고 덮어쓰지는 않는다. "기존 것 유지하고 격리본 삭제"도 그 자리에서는 뜻이 없다. 결과에 바뀐 이름이 보인다(`renamed`).
- **나란히 이름**: SPEC의 `이름 (restored)`, 그다음 `이름 (restored 2)`…를 따른다. 파일은 확장자를 끝에 둔다(`a (restored).txt`). 그래야 계속 열린다.
- **A6**: 이동 뒤 `restored` 갱신이 실패하면 그 자리에서 맞추기를 한 번 돌린다(목적지에서 찾아 `restored`). rename이 실패하면 `held`로 되돌린다. 되돌리기도 실패하면 맞추기에 맡긴다.
- **시험용 꺼짐 훅**: 격리와 같은 `Env.hook`(`BeforeRename`/`AfterRename`)을 쓴다.
- **하네스**: `quarantine_tests`의 하네스를 `pub(super)`로 열어 복원 테스트가 실제 스캔·선택·격리로 항목을 만든다. `scan_home`이 스캔 루트와 사용자 폴더를 따로 받는다(8.3 테스트).

**테스트**(`quarantine/restore_tests.rs`, 19개):
- 원래 위치로 복원하고 항목 폴더·매니페스트가 사라짐, 두 번째 복원은 `NotHeld`, 없는 id는 `NotFound`.
- 충돌: `Conflict`면 아무것도 안 바뀜, 나란히 복원은 `(restored)`가 있으면 `(restored 2)`, 기존 것은 그대로. 이름 규칙.
- 상위 없음: 거부하고 다른 위치를 제안, 상위를 만들지 않음, 기록됨.
- S12: 동기화 루트가 생김, 위에 동기화 표식이 생김, 감지 실패(S7), 상위가 정션이 됨(링크로 아무것도 안 감), 다른 볼륨(S10), 격리함 안의 항목이 바뀜.
- S12: 8.3 이름으로 스캔한 항목이 긴 이름으로 기록되고 그 이름으로 복원됨(8.3이 꺼진 볼륨이면 건너뜀. 이 PC에서는 돌았다).
- 다른 위치: 고른 폴더로 복원, 같은 이름이면 나란히, 취소·창 오류는 아무것도 안 바꿈(취소는 기록 안 함), 같은 검사(격리함 안, TestZone 밖, 없는 폴더).
- 꺼짐: rename 전 → 맞추기로 `held`, rename 뒤 → `restored`. A6: 기록 실패 뒤 맞추기로 `restored`. 다른 작업 중이면 거부.
- 실제 폴더 선택 창은 자동 테스트하지 않는다. T9에서 화면으로 확인한다.

## Eng 리뷰 (2026-12-28)

대상: 이 문서(`docs/plans/m4-quarantine.md`, 초안). 리뷰어: `/plan-eng-review`(Claude). 설계 문서 `docs/designs/clearcache-reclaim-core.md`를 기준으로 봤다.

### 범위 기록 (Scope Challenge)

- feature answers: 기능 빼기 제안 없음(모두 SPEC M4 완료 조건이거나 사용자가 정한 것: Q1~Q4); structure: A(Smaller arrangement, D2 답 2026-12-28); accepted scope: 계획 범위 그대로, Rust 모듈은 `mod`·`store`·`guard`·`fsops`·`restore`·`purge` 6개(`root`는 `guard`로, `apps`는 `mod`로); pending remedies: R1~R4(아래).
- 결과: scope accepted as-is.
- 복잡도: 새 Rust 파일 6개(+테스트), 새 화면 파일 5개, 고치는 기존 파일 약 9개(`policy.rs`, `protect.rs`, `tree.rs`, `scan/mod.rs`, `walk.rs`, `selection.rs`, `session.rs`, `commands.rs`, `syncroots.rs`, `App.tsx`, `SelectionBar.tsx`, `WarningModal.tsx`, `selection.ts`, `types.ts`) [estimated: 계획의 "구조"와 작업 목록에서 셈].
- 이미 있는 것: `check_item`·`ItemSnapshot`(`src-tauri/src/core/protect.rs:809-915`), `targets`(`scan/mod.rs:393`, `tree.rs:681`), `Blocked::ReadOnlyVolume`(`tree.rs:58`, `tree.rs:632`), `git_below`(`walk.rs:82-83`, 규칙 폴더 아래에서도 셈), `syncroots::detect_system`(`syncroots.rs:142`), `paths::verbatim`, `CancelToken`·세대(`session.rs`), 테스트 픽스처(`testzone.rs`).
- 검색: Aside 없음, 호스트 WebSearch로 두 가지 확인. (1) Win32 `FILE_RENAME_INFO` 문서는 `RootDirectory`를 NULL로 두라고 하고, 핸들 기준 이동은 커널 `FILE_RENAME_INFORMATION` 문서에만 있다(learn.microsoft.com `ns-winbase-file_rename_info`, `ns-ntifs-_file_rename_information`). (2) 안에 열린 파일이 있는 디렉터리 rename은 접근 거부(5)로 실패한다는 보고가 있고, 모든 핸들이 `FILE_SHARE_DELETE`로 열린 경우는 정해진 답을 찾지 못했다(T1 실험 대상). [Layer 1]
- TODOS.md: 없음.

**Scope Challenge 발견**
1. [INFORMATIONAL] (confidence: 9/10) `src-tauri/src/core/scan/walk.rs:82-83` — "`repo_root` is not looked for below a stopping rule folder" / `pub git_below: bool`. 규칙 폴더 아래의 `.git`은 순회가 이미 `git_below`로 센다. 계획 "M3에서 넘어온 것" 3번은 새 감지를 만들지 않고 이 값을 규칙 폴더 행에 올린다. 사실 정정(동작 같음), 반영함.
2. [INFORMATIONAL] (confidence: 9/10) `src-tauri/src/core/protect.rs:809` — `pub struct ItemSnapshot`은 테스트에서만 만든다(제품 코드 호출 없음). M4가 처음 쓰므로, 선택과 같은 정보로 만들도록 `ScanResult::snapshot(id)`를 `targets` 옆에 둔다(T3). 사실 정정, 반영함.

### 판단 기록 (Decision ledger)

### R1: 핸들 기준 이동·지우기를 어떤 API로 하나 (E3 포함)
Finding: A1, [CRITICAL] (confidence: 8/10), `docs/plans/m4-quarantine.md` 3절 11번 "`SetFileInformationByHandle(FileRenameInfo)`로 항목 핸들을 옮긴다. `RootDirectory`는 항목 폴더의 핸들", 리뷰어 plan-eng-review(Claude). Win32 문서는 이 필드를 NULL로 두라고 한다.
Plan baseline: 초안(승인 없음): rename은 `SetFileInformationByHandle` + `RootDirectory` 핸들, 지우기의 자식 열기는 미결 E3(추천 `NtCreateFile`).
Runtime evidence: 아직 코드 없음. 문서 충돌은 위 검색(1). 동작은 unknown, T1 실험으로 확인.
Comparison grid:
| 선택 | 지금 | A | B |
|---|---|---|---|
| R1 이동 방식 | Win32 + RootDirectory(문서와 어긋남) | `NtSetInformationFile(FileRenameInformationEx)`, RootDirectory=목적지 상위 핸들, 이름만 | `SetFileInformationByHandle`, RootDirectory=NULL, 목적지 전체 `verbatim` 경로 |
| R1 지우기의 자식 열기 | 미결 E3 | `NtCreateFile`, RootDirectory=부모 핸들 | 부모 경로 + 이름으로 `CreateFileW`(`verbatim`) |
| 상위 사슬 핸들(삭제 공유 없이 쥠) | 계획 3절 9번 | 그대로 | 그대로 |
| T1 실험 | 계획 T1 | 그대로 + NT 함수 동작 확인 | 그대로 |
| 그 밖의 R2~R4 | pending | pending | pending |
Question D3:
D3 — 격리·복원·완전 삭제에서 "경로를 다시 해석하지 않는" 이동·지우기를 어떤 Windows API로 할까요?
Project/branch/task: ClearCache m4 브랜치, M4 계획 eng 리뷰 아키텍처.
ELI10: 폴더를 옮길 때 "이 손잡이(핸들)로 잡은 폴더를, 저 손잡이로 잡은 폴더 안으로" 옮기면 중간에 누가 경로를 바꿔치기해도 엉뚱한 곳이 옮겨지지 않습니다. 계획은 이를 Win32 함수로 하려 했는데, 그 함수 문서는 "목적지 폴더 손잡이 칸은 비워 두라"고 합니다. 커널 함수(NtSetInformationFile, NtCreateFile)는 이 방식을 공식으로 지원합니다. 다른 길은 손잡이 대신 전체 경로를 주고, 상위 폴더를 잡아 두어 바꿔치기를 막는 것입니다.
Stakes if we pick wrong: 문서가 막는 방식을 쓰면 어떤 Windows에서 이동이 실패하거나 다르게 동작할 수 있고, 경로 방식을 쓰면 지우는 중에 안쪽이 링크로 바뀔 때 막는 장치가 하나 줄어듭니다.
Recommendation: A because 지우는 코드는 앱에서 가장 위험한 곳이고, 커널 문서가 보장하는 핸들 기준 방식은 경로 경합 자체를 없앱니다(추가 비용은 CC ~20분).
Completeness: A=9/10, B=7/10
Pros / cons:
A) NT 함수로 핸들 기준 (recommended)
  ✅ 이동 목적지와 지울 자식을 부모 손잡이 기준으로 열어 경로 바꿔치기가 끼어들 틈이 없습니다
  ✅ 커널 문서(FILE_RENAME_INFORMATION, NtCreateFile)가 이 사용법을 공식으로 설명합니다
  ❌ windows 크레이트의 Wdk 기능과 unsafe NT 호출이 늘어 릴리스 게이트 설명 분량이 조금 늡니다 (human: ~0.5일 / CC: ~20분 추가)
B) Win32 함수 + 전체 경로
  ✅ 문서화된 Win32 함수만 써서 코드와 설명이 짧습니다
  ✅ 상위 폴더 손잡이를 삭제 공유 없이 쥐면 상위 바꿔치기는 여전히 막습니다
  ❌ 지우는 중에 안쪽 폴더가 링크로 바뀌는 경우는 경로를 다시 해석하므로 S1 보장이 "위협 모델 밖"이라는 가정에 기댑니다
Net: 커널 함수 조금 더 쓰는 비용으로 경로 경합을 없앨지, 문서화된 Win32만 쓰고 상위 잠금에 기댈지입니다.
Header: 핸들 API
Options:
A) NT 함수로 핸들 기준 (recommended)
이동은 NtSetInformationFile(FileRenameInformationEx, 목적지 상위 핸들 + 이름), 완전 삭제의 자식 열기는 NtCreateFile(부모 핸들 기준). Wdk 기능 추가. 상위 사슬 핸들과 T1 실험은 그대로, T1에서 NT 함수 동작(디렉터리·파일 이동, 다른 볼륨 실패, 실패 시 변화 없음)을 확인. (human: ~0.5일 / CC: ~20분 추가)
B) Win32 함수 + 전체 경로
이동은 SetFileInformationByHandle(RootDirectory=NULL, 목적지 전체 verbatim 경로), 완전 삭제의 자식은 경로로 CreateFileW. 상위 사슬 핸들과 T1 실험은 그대로. 지우는 중 안쪽 링크 바꿔치기는 위협 모델 밖으로 둠.

State: approved
Actual answer: A) NT 함수로 핸들 기준 (recommended) — D3 답, 2026-12-28
Accepted scope: 이동(격리·복원)은 `NtSetInformationFile(FileRenameInformationEx)`, RootDirectory=목적지 상위 핸들 + 이름 하나, 덮어쓰기 없음. 완전 삭제의 자식 열기는 `NtCreateFile`(부모 핸들 기준). `windows` 크레이트 `Wdk_Storage_FileSystem` 기능 추가. 상위 사슬 핸들과 T1 실험은 그대로, T1에서 NT 함수 동작(디렉터리·파일 이동, 다른 볼륨 실패, 실패 시 변화 없음) 확인. 본문 3절 11번, 4절 7번, 5절 4번, 의존성, 조심할 점, 미결 E3에 반영.
History: none

### R2: 복원·완전 삭제가 스캔 세대를 확인하나 (D4 문구)
Finding: A2, [INFORMATIONAL] (confidence: 9/10), `SPEC.md` 안전 규칙 "격리·복원 커맨드는 요청에 실린 세대 번호가 현재 스캔의 세대와 다르면 **무조건 거부한다**"와 이 문서 4절 "스캔 세대가 아니라 격리 기록 id를 받는다", 리뷰어 plan-eng-review(Claude). 사용자 결정(D4, 2026-10-30)의 문구와 계획이 어긋난다(binding-decisions).
Plan baseline: D4(사용자 2026-10-30): 격리·복원 커맨드는 세대가 다르면 무조건 거부. 계획 초안: 복원·완전 삭제는 격리 기록 id(AUTOINCREMENT, 다시 쓰지 않음)만 받음.
Runtime evidence: D4의 목적은 "이전 스캔의 노드 id가 다른 폴더를 가리킬 수 있음"(SPEC "스캔 세대 확인")이다. 노드 id는 스캔마다 다시 매긴다(`scan/mod.rs` `FlatNode.id`). 격리 기록 id는 아직 코드 없음(계획 2절).
Comparison grid:
| 선택 | 지금 | A | B |
|---|---|---|---|
| R2 격리 커맨드의 세대 확인 | D4: 무조건 거부 | 그대로(무조건 거부) | 그대로(무조건 거부) |
| R2 복원·완전 삭제의 입력 | 계획: 격리 기록 id | 격리 기록 id + 상태 확인, 세대 안 받음 | 격리 기록 id + 현재 스캔 세대도 받아 다르면 거부 |
| SPEC 문구 | "격리·복원 커맨드는 세대…" | "격리 커맨드는 세대, 복원·완전 삭제는 다시 쓰지 않는 기록 id"로 고침 | 그대로 |
| R1 | approved(D3) | 그대로 | 그대로 |
| R3·R4 | pending | pending | pending |
Question D4:
D4 — 복원·완전 삭제 커맨드도 "스캔 세대가 다르면 무조건 거부"를 지킬까요?
Project/branch/task: ClearCache m4 브랜치, M4 계획 eng 리뷰 아키텍처(예전 결정 D4와 맞추기).
ELI10: 예전에 "격리·복원 커맨드는 스캔 번호가 다르면 무조건 거부"로 정하셨습니다. 이유는 스캔마다 행 번호를 새로 매겨서, 옛 번호가 다른 폴더를 가리킬 수 있기 때문이었습니다. 그런데 복원과 완전 삭제는 스캔 행이 아니라 격리함 기록 번호를 쓰고, 이 번호는 절대 다시 쓰지 않으므로 옛 번호가 다른 항목을 가리킬 수 없습니다. 그래서 계획은 복원·완전 삭제에서 스캔 번호를 받지 않습니다. 격리 커맨드는 그대로 스캔 번호를 확인합니다.
Stakes if we pick wrong: 스캔 번호까지 요구하면 새로 스캔할 때마다 격리함 화면의 복원·완전 삭제가 막혀 다시 불러와야 하고, 안 요구하면 SPEC 문구를 고쳐야 합니다(안전은 기록 번호와 상태 확인이 지킴).
Recommendation: A because 옛 번호가 다른 항목을 가리키는 문제가 기록 번호에서는 생길 수 없어 D4의 목적이 그대로 지켜지고, 스캔과 무관한 격리함 화면이 스캔 때문에 막히지 않습니다.
Note: options differ in kind, not coverage — no completeness score.
Pros / cons:
A) 기록 id만, SPEC 문구 고침 (recommended)
  ✅ 다시 쓰지 않는 기록 번호와 상태(보관 중인지) 확인으로 옛 번호 문제가 원천적으로 없습니다
  ✅ 새 스캔을 해도 격리함 화면의 복원·완전 삭제가 그대로 됩니다
  ❌ 사용자가 정한 D4 문구를 "격리는 세대, 복원·완전 삭제는 기록 id"로 고쳐야 합니다
B) 기록 id + 스캔 세대도 확인
  ✅ D4 문구를 글자 그대로 지킵니다
  ✅ 화면이 오래 열려 있었다는 사실을 한 번 더 잡아냅니다
  ❌ 격리함은 스캔과 무관한데 새 스캔마다 목록을 다시 받아야 하고 그 사이 누름이 거부됩니다
Net: D4의 목적(옛 번호 오작동 막기)을 기록 번호로 지키고 문구를 고칠지, 문구를 글자 그대로 지킬지입니다.
Header: D4 범위
Options:
A) 기록 id만, SPEC 문구 고침 (recommended)
복원·완전 삭제는 격리 기록 id(다시 쓰지 않음)와 상태 확인만 하고 스캔 세대는 받지 않는다. 격리 커맨드는 D4대로 세대가 다르면 무조건 거부. SPEC 안전 규칙 "스캔 세대 확인" 문구를 "격리 커맨드는 세대, 복원·완전 삭제는 다시 쓰지 않는 기록 id"로 고친다(T10).
B) 기록 id + 스캔 세대도 확인
복원·완전 삭제도 현재 스캔 세대를 함께 받아 다르면 거부한다. 격리 커맨드는 D4 그대로. SPEC 문구는 그대로.

State: approved
Actual answer: A) 기록 id만, SPEC 문구 고침 (recommended) — D4 답, 2026-12-28
Accepted scope: 복원·완전 삭제 커맨드는 격리 기록 id(AUTOINCREMENT, 다시 쓰지 않음)와 상태 확인만 하고 스캔 세대는 받지 않는다. 격리 커맨드는 D4대로 세대가 다르면 무조건 거부하고 기록한다. SPEC 안전 규칙 "스캔 세대 확인" 문구를 "격리 커맨드는 세대, 복원·완전 삭제는 다시 쓰지 않는 기록 id"로 고친다(T10). 본문 4절에 반영.
History: none

### R3: 스캔 때 파일 ID를 어디서 얻나 (E1)
Finding: A3, [CRITICAL] (confidence: 9/10), 이 문서 3절 9번 "볼륨 번호와 파일 ID(`FILE_ID_INFO`)가 스캔 때 기록과 같아야 한다(미결 E1)"와 `src-tauri/src/core/scan/mod.rs:59-94` `pub struct FlatNode`(파일 ID 필드 없음), 리뷰어 plan-eng-review(Claude). 1차 감사 4번 요구사항(`m3-rules.md` "검사와 이동 사이의 바꿔치기")이 쓸 기준값이 지금 없다.
Plan baseline: 초안 미결 E1, 추천 (가). 승인 없음.
Runtime evidence: 순회는 `read_dir` 목록만 쓰고 파일을 열지 않는다(`walk.rs`, SPEC S8). `FlatNode`에 파일 ID 없음. 여는 비용은 측정 안 함(unknown) [estimated: 디렉터리 하나 여는 데 수십 µs, 행 수천 개면 1초 안쪽].
Comparison grid:
| 선택 | 지금 | A | B | C |
|---|---|---|---|---|
| R3 파일 ID를 얻는 때와 곳 | 없음 | 정리(tidy) 뒤, 선택할 수 있는 행과 Temp 구성원만 `FILE_READ_ATTRIBUTES`로 열어 `FILE_ID_INFO` 기록 | 순회를 디렉터리 핸들 목록(`FileIdExtdDirectoryInfo`)으로 바꿔 모든 항목의 ID | 행을 누를 때(`press_row`·묶음·자동 체크) 열어 기록 |
| 막는 구간 | — | 스캔 → 격리 | 스캔 → 격리 | 체크 → 격리 |
| 바뀌는 M2 코드 | — | 없음(정리 뒤 단계 추가) | 순회 목록 함수와 골든 테스트 | 선택 코드 |
| 열지 않는 것(S8) | — | 막힌 행(동기화·클라우드)은 열지 않음 | 열지 않음(목록만) | 막힌 행은 누를 수 없음 |
| R1·R2 | approved | 그대로 | 그대로 | 그대로 |
| R4 | pending | pending | pending | pending |
Question D5:
D5 — 격리 직전 "스캔 때 본 그 폴더가 맞는지" 비교할 파일 ID를 언제 기록할까요?
Project/branch/task: ClearCache m4 브랜치, M4 계획 eng 리뷰 아키텍처(미결 E1).
ELI10: 격리 직전에 폴더의 주민번호 같은 파일 ID를 보고, 스캔 때와 같은 폴더인지 확인하기로 했습니다(누가 지우고 같은 이름으로 새로 만들었거나 바꿔치기했으면 거부). 그런데 지금 스캔은 파일을 열지 않아 ID를 기록하지 않습니다. 스캔이 끝난 뒤 고를 수 있는 행만 잠깐 열어 기록하는 안(A), 스캔 방식 자체를 바꿔 모든 항목의 ID를 얻는 안(B), 체크할 때 기록하는 안(C)이 있습니다.
Stakes if we pick wrong: 기준값이 없으면 바꿔치기 확인이 빠지고, 스캔 방식을 바꾸면 이미 검증한 M2 스캐너와 골든 테스트를 크게 다시 만져야 하며, 체크할 때 기록하면 스캔과 체크 사이의 변화는 못 잡습니다.
Recommendation: A because 이미 검증한 스캐너를 건드리지 않고 "스캔 때 본 그 폴더"를 그대로 고정하며 비용이 행 수천 번 열기(1초 안쪽 추정)뿐입니다.
Completeness: A=9/10, B=9/10, C=7/10
Pros / cons:
A) 정리 뒤 고를 수 있는 행만 (recommended)
  ✅ M2 스캐너와 골든 테스트를 바꾸지 않고 정리 뒤 단계 하나만 더합니다
  ✅ 스캔부터 격리까지 전 구간의 바꿔치기와 재생성을 잡습니다
  ❌ 스캔이 끝날 때 폴더 수천 개를 한 번씩 더 열어 결과가 조금 늦어질 수 있습니다(T9에서 측정) (human: ~0.5일 / CC: ~20분)
B) 스캔을 핸들 목록으로 바꿈
  ✅ 모든 항목의 ID를 추가 열기 없이 얻고 목록 읽기도 빨라질 수 있습니다
  ✅ 나중에 다른 기능도 ID를 쓸 수 있습니다
  ❌ 검증을 마친 M2 순회 코드와 골든 테스트를 크게 바꿔 회귀 위험이 큽니다 (human: ~3일 / CC: ~2시간)
C) 체크할 때 기록
  ✅ 실제로 고른 행만 열어 비용이 가장 작습니다
  ✅ 스캔 결과 표시가 늦어지지 않습니다
  ❌ 스캔과 체크 사이에 폴더가 바뀐 경우는 못 잡고, 자동 체크·묶음 누름마다 디스크를 엽니다 (human: ~0.5일 / CC: ~20분)
Net: 작은 추가 단계로 전 구간을 지킬지, 스캐너를 갈아엎을지, 구간 일부만 지킬지입니다.
Header: 파일 ID
Options:
A) 정리 뒤 고를 수 있는 행만 (recommended)
정리(tidy) 뒤 선택할 수 있는 행과 Temp 구성원만 FILE_READ_ATTRIBUTES로 열어 FILE_ID_INFO(볼륨 번호 + 파일 ID)를 ScanResult에 기록. 막힌 행(동기화·클라우드)은 열지 않음. 못 열면 그 행은 "확인 불가"로 막음. M2 순회는 그대로. 비용은 T9에서 측정. (human: ~0.5일 / CC: ~20분)
B) 스캔을 핸들 목록으로 바꿈
M2 순회의 목록 읽기를 디렉터리 핸들 + FileIdExtdDirectoryInfo로 바꿔 모든 항목의 ID를 얻음. 골든 테스트와 순회 테스트를 다시 맞춤. (human: ~3일 / CC: ~2시간)
C) 체크할 때 기록
press_row·묶음 누름·자동 체크 때 그 행을 열어 ID를 기록. 스캔과 체크 사이 변화는 범위 밖. (human: ~0.5일 / CC: ~20분)

State: approved
Actual answer: A) 정리 뒤 고를 수 있는 행만 (recommended) — D5 답, 2026-12-29
Accepted scope: 정리(tidy) 뒤 선택할 수 있는 행과 Temp 구성원만 `FILE_READ_ATTRIBUTES`(+ `FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS`)로 열어 `FILE_ID_INFO`(볼륨 번호 + 파일 ID)를 `ScanResult`에 기록한다. 막힌 행(동기화·클라우드 등)은 열지 않는다. 못 열면 그 행은 "확인 불가"로 막는다. M2 순회는 그대로. 비용은 T9에서 잰다. 격리 직전 3절 9번이 이 값과 비교한다. 본문 3절 9번, 미결 E1, T3에 반영.
History: none

### R4: 격리·복원·완전 삭제 작업 중 선택과 계산 (E5)
Finding: A4, [INFORMATIONAL] (confidence: 8/10), 이 문서 "조심할 점" "격리·복원·완전 삭제 작업 중에는 새 스캔을 거부한다"와 미결 E5 "격리 중에는 선택 계산 작업자를 멈추고 체크를 막는다(안), 아니면 따로 둔다", 리뷰어 plan-eng-review(Claude). 작업 중 체크가 들어오면 선택 계산이 옮기는 중인 폴더를 읽을 수 있다(`selection.rs` 작업자는 `targets`로 디스크를 읽음).
Plan baseline: 새 스캔 거부는 초안에 있음(승인 없음). 선택·계산은 미결 E5.
Runtime evidence: 선택 작업자는 하나이고 대기열이 있다(`selection.rs` 머리 주석, `claim_worker`). 격리 버튼은 계산 중이면 꺼지므로(7절) 작업 시작 때는 계산이 없다. 작업 중 누름은 아직 막는 코드 없음.
Comparison grid:
| 선택 | 지금 | A | B |
|---|---|---|---|
| R4 작업 중 체크·묶음·[미리 고른 것 해제] | 미결 | "격리 작업 중"으로 거부(알림 줄) | 허용. 작업은 시작 때의 id 목록만 씀, 새 계산은 작업이 끝날 때까지 대기열에서 기다림 |
| R4 작업 중 새 스캔 | 거부(초안) | 거부 | 거부 |
| R4 작업 중 [계산 취소] | 없음 | 계산이 없으므로 숨김 | 대기 중 계산만 취소 |
| R1~R3 | approved | 그대로 | 그대로 |
Question D6:
D6 — 격리·복원·완전 삭제가 돌아가는 동안 체크를 받을까요?
Project/branch/task: ClearCache m4 브랜치, M4 계획 eng 리뷰 아키텍처(미결 E5).
ELI10: 격리 작업은 고른 폴더를 하나씩 검사하고 옮기느라 수십 초 걸릴 수 있습니다. 그동안 사용자가 다른 행을 체크하면 확보량 계산이 시작되어, 옮기고 있는 폴더 근처를 동시에 읽게 됩니다. 작업 중에는 체크를 막는 안(A)과, 체크는 받되 계산은 작업이 끝난 뒤로 미루는 안(B)이 있습니다. 새 스캔은 두 안 모두 막습니다.
Stakes if we pick wrong: 막으면 작업이 끝날 때까지 기다려야 하고, 받으면 작업 도중 바뀐 선택과 결과 화면이 섞여 무엇이 옮겨졌는지 헷갈릴 수 있습니다.
Recommendation: A because 작업 중 화면 상태가 고정되어 결과(옮김·건너뜀)와 선택이 섞이지 않고, 막는 코드가 거부 하나로 단순합니다.
Note: options differ in kind, not coverage — no completeness score.
Pros / cons:
A) 작업 중 체크 거부 (recommended)
  ✅ 작업 중 표와 선택이 그대로라 결과 묶음(옮김·건너뜀)이 고른 것과 정확히 맞습니다
  ✅ 거부 이유 하나("격리 작업 중")만 더하면 되어 코드와 테스트가 작습니다
  ❌ 큰 폴더를 여러 개 옮길 때 끝날 때까지 다른 행을 체크할 수 없습니다
B) 체크 허용, 계산은 뒤로
  ✅ 작업 중에도 다음에 옮길 것을 골라 둘 수 있습니다
  ✅ 작업은 시작 때의 목록만 써서 안전 판단은 바뀌지 않습니다
  ❌ 대기열을 작업과 맞물려 멈추고 다시 시작하는 코드와 테스트가 늘고, 옮긴 행과 새로 고른 행이 화면에서 섞입니다
Net: 작업 중 화면을 고정할지, 다음 선택을 미리 받을지입니다.
Header: 작업 중 체크
Options:
A) 작업 중 체크 거부 (recommended)
격리·복원·완전 삭제 작업 중에는 체크·묶음 누름·[미리 고른 것 해제]를 "격리 작업 중"으로 거부하고 알림 줄에 보인다. 새 스캔도 거부. 작업 시작 때 계산이 없으므로 [계산 취소]는 보이지 않는다. 테스트: 작업 중 누름·새 스캔 거부.
B) 체크 허용, 계산은 뒤로
작업 중에도 체크를 받되 확보량 계산은 작업이 끝날 때까지 대기열에서 기다린다. 작업은 시작 때의 id 목록만 쓴다. 새 스캔은 거부. 테스트: 작업 중 누름이 계산을 미루고 끝난 뒤 이어지는지.

State: approved
Actual answer: A) 작업 중 체크 거부 (recommended) — D6 답, 2026-12-29
Accepted scope: 격리·복원·완전 삭제 작업 중에는 체크·묶음 누름·[미리 고른 것 해제]를 "격리 작업 중"으로 거부하고 알림 줄에 보인다. 새 스캔도 거부. 작업 시작 때 계산이 없으므로 [계산 취소]는 보이지 않는다. 테스트: 작업 중 누름·새 스캔 거부. 본문 조심할 점, 미결 E5, T3·T4에 반영.
History: none


Approval readiness: PASS — R1(D3 답: NT 함수로 핸들 기준), R2(D4 답: 기록 id만, SPEC 문구 고침), R3(D5 답: 정리 뒤 고를 수 있는 행만), R4(D6 답: 작업 중 체크 거부). A5~A7·C1~C3·P1은 승인된 동작(먼저 기록, S3 문구, SPEC)을 지키는 데 필요한 구현이라 따로 묻지 않음. 회귀 계약은 Q3·D6 답이 정한 차이만 허용.

### 1. 아키텍처

**두 가지 모양(design-twice)**
- 모양 A(채택): 상태의 주인은 SQLite 하나(`store.rs`). 매니페스트는 옮기기 전에 한 번 쓰고 다시 쓰지 않는 복구용 사본. 디스크를 바꾸는 함수는 `fsops.rs`에만 있고, 부르기 전에 `guard.rs`의 허가(관리자 아님, 격리함 확인, 디버그 TestZone)를 받는다. 흐름(`mod.rs`·`restore.rs`·`purge.rs`)은 이 둘을 조합만 한다.
- 모양 B(대안, 5줄 스케치): DB 없이 항목마다 `state.json`이 상태를 갖고, 작업 기록은 `action_log.jsonl`.
  ```
  struct Entry { dir: PathBuf, state: State }          // state.json 읽고 씀
  fn quarantine(item) -> Result<Entry>                  // not implemented
  fn list() -> Vec<Entry>   // SID 폴더를 훑어 state.json을 모음
  fn restore(e: &Entry) -> Result<()>                   // not implemented
  fn purge(e: &Entry) -> Result<Receipt>                // not implemented
  ```
- 고른 이유: B는 상태가 항목 수만큼 흩어져(쪼개진 주인), 꺼짐 복구 때 반쯤 쓴 `state.json`을 따로 다뤄야 하고, M5가 어차피 SQLite를 들인다. A는 상태 변경을 트랜잭션 하나로 묶고 공개 면(커맨드 5개)이 작다.
- 빨간 깃발 점검: (5) 쪼개진 주인 — 매니페스트를 불변 사본으로 두어 상태는 DB만 가짐(통과). (6) 한 일에 두 길 — 이동은 `fsops::move_by_handle` 하나, 격리·복원이 같이 씀(통과). (8) 손으로 맞추는 목록 — 격리함 루트를 스캔 제외·보호 판정·`guard`가 각자 갖지 않고 `QuarantineRoot` 하나에서 얻음(1절, 통과). (7) 가져다 쓰는 내부 — `fsops`의 바꾸는 함수는 `guard`가 내준 허가 값(`DiskWrite` 토큰 타입)을 인자로 받아, 허가 없이 부르면 컴파일되지 않게 한다(구현 메모).

**흐름**
```
화면 [선택 항목 격리]
  └► quarantine_selected(gen, seq, ids) ── 관문: 관리자? 세대? ids==선택됨? DB? 격리함 ACL? 동기화 재감지
        └► 항목마다 ── targets → TestZone(디버그) → check_item → judge 재판정 → repo_inside
                     → 같은 볼륨 → 앱 실행 → Temp 나이 → 핸들 열기·파일 ID·상위 사슬 쥠
                     → 매니페스트·DB moving → NtSetInformationFile(rename) ─┬ 실패: 지우고 "사용 중"/오류
                                                                            └ 성공: 도착 확인 → DB held
        (DB 갱신 실패 → 멈춤 → 그 자리 reconcile)
상태: moving ─► held ─► restoring ─► restored
                 │  └► purging ─► deleted | partial ─(재시도)► purging
                 └► missing (reconcile)
```

**발견**
- A1~A4: 위 판단 기록 R1~R4(D3~D6, 모두 승인).
- [INFORMATIONAL] (confidence: 9/10) 3절 원래 글 "각 항목 폴더에는 항목 자체(원래 이름 그대로)와 `manifest.json`" — 이름이 `manifest.json`인 항목이면 이동이 이름 충돌로 실패한다(A5). 매니페스트를 `<날짜>\<항목 id>.json`으로 옮김. 승인된 먼저 기록·복구 동작을 지키는 데 필요한 수정이라 반영함.
- [CRITICAL] (confidence: 8/10) 2절 "먼저 기록하고 옮긴다" — rename 성공 뒤 DB 갱신 실패가 다루어지지 않았다(A6). 남은 항목을 멈추고 그 자리에서 맞추기. 승인된 먼저 기록 계약의 오류 경로라 반영함.
- [INFORMATIONAL] (confidence: 7/10) 4절 6번 `IFileOpenDialog` — COM 아파트와 주인 창 조건이 없었다(A7). 전용 STA 스레드 + 앱 창 주인, 고르는 부분 주입. 반영함.
- 결과: 아키텍처 발견 7건(A1~A7). Dispositions: A1 accepted(D3), A2 accepted(D4), A3 accepted(D5), A4 accepted(D6), A5·A6·A7 accepted(필요한 구현, 질문 없음).

### 2. 코드 품질

- [INFORMATIONAL] (confidence: 9/10) 3절 4번 원래 글 "등급이 스캔 때보다 덜 보수적이지 않아야" — SPEC S3는 "스캔 이후 무언가 바뀌었으면 이유를 보여주고 거부"라서 한 방향 비교는 SPEC보다 느슨하다(C1). 하나라도 다르면 거부로 고침(E2를 SPEC 문구로 정함).
- [INFORMATIONAL] (confidence: 8/10) 3절 11번 — 어떤 오류를 "사용 중"으로 보일지 정해지지 않았다(C2). 공유 위반·접근 거부·잠금만 "사용 중", 나머지는 오류 코드와 "옮기지 못함".
- [INFORMATIONAL] (confidence: 9/10) `src-tauri/src/core/scan/walk.rs:523` `node.contains_repo |= c.repo_root || c.contains_repo;` — 계획이 새로 쓰려던 이름 `contains_repo`가 순회에 이미 다른 뜻(규칙 밖 저장소 전파)으로 있다(C3). 새 값은 `repo_inside`로 이름을 바꿈.
- 범위 점검 1·2(`git_below` 재사용, `ScanResult::snapshot`)는 공유 코드 판단: 둘 다 기존 함수를 그대로 쓰는 것이라 새 추출 없음.
- 결과: 코드 품질 발견 3건(C1~C3). Dispositions: 모두 accepted(SPEC 문구·필요한 구현).

### 3. 테스트

테스트 틀: Rust `cargo test`(픽스처는 `testzone.rs`), 화면 Vitest + jsdom(`npm test`, PowerShell에서 실행).

```
CODE PATHS                                              USER FLOWS
[+] quarantine/mod.rs  quarantine_selected              [+] 고르고 격리
  ├── 관문 관리자 토큰 ── [GAP→계획됨] 토큰 주입          ├── [GAP→계획됨] 확인 모달 → 진행 → 결과 [→E2E 수동 T9]
  ├── 관문 세대 다름 ──── [GAP→계획됨] D4 거부+기록      ├── [GAP→계획됨] 버튼 연타(작업 하나만)
  ├── 관문 ids≠선택됨 ─── [GAP→계획됨] Changed            └── [GAP→계획됨] 작업 중 체크·새 스캔 거부(D6)
  ├── 관문 DB·ACL ─────── [GAP→계획됨] DB 잠김, SID 폴더 정션 [+] 격리함
  ├── 항목 targets ────── [★★★ 기존] t5_audit_1             ├── [GAP→계획됨] 복원 원래 위치
  ├── check_item ──────── [★★★ 기존] audit_* · S2·S11 추가   ├── [GAP→계획됨] 충돌 3가지·(restored 2)
  ├── judge 재판정 ────── [GAP→계획됨] S3 판정 바뀜          ├── [GAP→계획됨] 다른 위치(주입 FolderPicker)
  ├── repo_inside ─────── [GAP→계획됨] Q3 스캔 뒤 .git       ├── [GAP→계획됨] 완전 삭제 모달(체크 전 꺼짐)
  ├── 같은 볼륨 ───────── [GAP→계획됨] S10 주입              └── [GAP→계획됨] 7일 알림, 관리자 안내 줄
  ├── 앱 실행 ─────────── [GAP→계획됨] S6 프로세스 목록 주입   [+] 꺼짐 복구
  ├── Temp 나이 ───────── [GAP→계획됨] D10 열린 채 쓰기       ├── [GAP→계획됨] rename 직후 멈춤 → held
  ├── 핸들·파일 ID ────── [GAP→계획됨] S3 다시 만든 폴더       ├── [GAP→계획됨] rename 전 멈춤 → 원래 위치
  ├── 상위 사슬 ───────── [GAP→계획됨] 바꿔치기 훅            └── [GAP→계획됨] DB 지움 → 매니페스트
  ├── rename 실패 ─────── [GAP→계획됨] S6 열린 파일
  ├── DB 갱신 실패 ────── [GAP 새로 추가] A6
  └── manifest 이름 ───── [GAP 새로 추가] A5 항목 이름 manifest.json
[+] purge.rs ── [GAP→계획됨] S1 정션·심링크, 지우는 중 정션 훅, S5 잠금·재시도, S8, 읽기 전용, 깊이 480
[+] restore.rs ── [GAP→계획됨] S12, 8.3 이름
[+] guard.rs ── [GAP→계획됨] S4 ACL·SID·다른 SID, 디버그 TestZone 밖 거부, 뮤텍스 두 번째 실행
[+] fsops.rs ── [GAP→계획됨] T1 실험 기록 + 끝 점 쌍둥이·MAX_PATH·짝 없는 서로게이트
[+] commands.rs ── [GAP→계획됨] 시그니처 표(경로 문자열 없음)

COVERAGE: 기존으로 덮인 경로 2/36, 나머지는 모두 계획의 "테스트"에 있음(새로 추가 2: A5·A6)
```

- 새로 넣을 테스트(계획 "테스트"에 더함):
  - `a6_db_update_failure_stops_and_reconciles` — Value: protects=rename 뒤 DB 갱신이 실패해도 항목이 격리함 목록에서 사라지지 않음; fails_when=갱신 실패를 무시하고 다음 항목으로 가거나 행을 지움; why_new=꺼짐 복구 테스트는 프로세스 재시작만 봄; seam=store 쓰기 실패 주입(제품 코드의 `Store` 트레이트); no_claim=실제 디스크 가득 참은 흉내만 냄.
  - `a5_item_named_manifest_json_moves` — Value: protects=이름이 `manifest.json`인 Temp 구성원도 옮겨짐; fails_when=매니페스트를 항목 폴더 안에 다시 둠; why_new=다른 테스트는 흔한 이름만 씀; seam=none; no_claim=none beyond protects.
- 회귀 계약(IRON RULE): M3의 선택·계산 동작은 바뀌지 않아야 한다. 바뀌는 곳은 `repo_inside` 행(자동 체크·묶음에서 빠짐, Q3에서 정함), 작업 중 거부(D6), `Blocked::Quarantined`, `get_selection` 세대. 지키는 것: 기존 `selection::tests`·`scan::tests`·`audit_*`·화면 테스트 74개가 그대로 통과(계획 승인 Q3·D6이 정한 차이만 테스트를 고침). 별도 질문 없이 Q3·D6 답이 의도한 차이를 정한다.
- 없어지는 테스트: 없음.
- 결과: 테스트 빈틈 2건 새로 찾음(A5·A6, 계획에 더함).

### 4. 성능

- [INFORMATIONAL] (confidence: 7/10) 3절 항목별 3번 `check_item` — 하위 전체를 목록으로 읽는다(`protect.rs` `check_subtree`). 규모: 큰 `node_modules` 하나 약 3만 파일 [measured: T13, 초당 약 1.7만 파일 → 약 1.8초], 20개면 약 35초 [estimated]. 진행 줄과 중지가 계획에 있음. T9에서 잰다.
- [INFORMATIONAL] (confidence: 7/10) 5절 완전 삭제 — 진행 표시가 없었다(P1). 항목별 진행 이벤트를 더함. 규모 unknown(T9에서 잼).
- [INFORMATIONAL] (confidence: 6/10) D5 파일 ID 기록 — 스캔 끝에 선택할 수 있는 행 수천 번 열기 [estimated: 1초 안쪽], T9에서 잼. Medium confidence, verify this is actually an issue.
- SQLite: 항목마다 쓰기 2~3번, 수십 항목이라 무시할 수준 [estimated]. 시작할 때 맞추기는 자기 SID 폴더의 날짜 폴더만 훑음.
- 결과: 성능 발견 3건(P1~P3). Dispositions: P1 accepted(필요한 구현), P2·P3 측정은 T9.

### 바깥 검토 (Outside Voice)

- Codex 없음(`CODEX_MODE: not_installed`). 사용자 답 D7(A, 안전 위주)으로 Claude Plan 에이전트를 5분 제한으로 돌렸으나 5분 안에 완성된 보고가 오지 않아 멈춤. 부분 결과는 쓰지 않음.
- 기록: outside_status unavailable(이유: no complete report within five minutes). 바깥 검토 범위는 비어 있고, 구현 뒤 감사 세션이 그 몫을 한다.

### TODOS.md

- 제안 없음. 이 저장소에는 TODOS.md가 없고, 미뤄 둔 일은 이 계획의 "범위"와 `docs/plans/leftover-app-data.md`(M4b)에 이미 있다.

### NOT in scope

- 다른 드라이브 항목 격리(복사 후 지우기): Q1에서 고를 때 막기로 정함, 복사 경로는 M4에 없다.
- 관리자 권한 실행: 관문에서 거부만 한다. 관리자용 격리함은 만들지 않는다.
- 남은 앱 데이터 찾기: M4b(`docs/plans/leftover-app-data.md`)로 미룸.
- 자동 완전 삭제(7일 지나면 지우기): 알림만, 지우기는 사용자가 누를 때만(SPEC).
- 바깥 공격자 대비(ACL 바꿔치기를 노리는 로컬 공격): 위협 모델 밖. 상위 사슬 쥐기는 앱 버그와 사용자 실수용.

### What already exists

- 재사용: `check_item`·`ItemSnapshot`(`protect.rs`), `ScanResult::targets`, `Blocked::ReadOnlyVolume`(Q1), `git_below`(Q3), `syncroots::detect_system`, `paths::verbatim`, `CancelToken`·세대(`session.rs`), `testzone.rs` 픽스처. 범위 점검 1·2에 근거.
- 새로 만듦: 이동·지우기 핸들 함수(`fsops.rs`), 기록(`store.rs`), 관문(`guard.rs`). 저장소에 같은 일을 하는 코드가 없다(디스크를 바꾸는 코드는 M4 전까지 금지였음).
- 공유 코드 추출: 없음. 이동 함수 하나를 격리·복원이 같이 쓰는 것은 같은 동작이라 공유(빨간 깃발 6 통과).

### Failure modes

| 경로 | 현실적인 실패 | 테스트 | 처리 | 사용자가 보나 |
|---|---|---|---|---|
| 관문 | 스캔 뒤 선택이 바뀜 | 세대·ids 테스트 | Changed 거부 | 예, 이유 줄 |
| 항목 검사 | 스캔 뒤 같은 이름으로 다시 만든 폴더 | S3 파일 ID | 거부 | 예 |
| rename | 열린 파일 | S6 | "사용 중"으로 건너뜀 | 예 |
| rename 뒤 | DB 갱신 실패 | A6 | 멈춤 + 맞추기 | 예, 오류 줄 |
| 꺼짐 | rename 직후 앱 종료 | 꺼짐 복구 | 시작할 때 맞추기 | 예, 격리함에 보임 |
| 완전 삭제 | 안쪽 파일 잠김 | S5 | partial + 재시도 | 예 |
| 완전 삭제 | 정션이 밖을 가리킴 | S1 | 링크만 지움 | 해당 없음(정상 동작) |
| 복원 | 원래 자리에 같은 이름 | 충돌 테스트 | 세 가지 선택 | 예, 모달 |
| 복원 | 다른 위치 대화상자 취소 | 주입 FolderPicker | 아무것도 안 바뀜 | 예 |
| 영수증 | 다른 프로그램이 동시에 씀 | 없음(no_claim) | 차이를 그대로 적음 | 숫자가 조금 다를 수 있음, 조용하지만 해 없음 |

- critical gap: 0(테스트·처리 둘 다 없고 조용한 실패는 없음).

### Worktree parallelization strategy

| Step | Modules touched | Depends on |
|------|----------------|------------|
| T0 동기화 도구 | `core/syncroots` | — |
| T1 fsops | `core/quarantine` | — |
| T2 store·guard | `core/quarantine`, `core/policy`·`protect` | T1 |
| T3 스캔 준비 | `core/scan`, `core/selection`, `session` | — |
| T4 격리 흐름 | `core/quarantine` | T1, T2, T3 |
| T5 복원 / T6 완전 삭제 | `core/quarantine` | T4 |
| T7 커맨드 | `commands`, `core/quarantine` | T4 |
| T8 화면 | `src/` | T7 |

- Lane A: T1 → T2 → T4 → T5 → T6 → T7 (`core/quarantine` 공유, 순서대로)
- Lane B: T3 (`core/scan`·`selection`, 독립)
- Lane C: T0 (`core/syncroots`, 독립)
- Execution order: A·B·C를 같이 시작할 수 있으나, 이 프로젝트는 한 세션이 작업마다 커밋하는 방식이라 순서대로 진행(T0 → T10). T4 전에 T3이 끝나야 한다.
- Conflict flags: `protect.rs`(T2 루트 연결, T3 snapshot)와 `commands.rs`(T3 세대, T7) — 순서대로 하면 충돌 없음.

### 리뷰 발견 → 작업

리뷰 발견은 모두 위 "Implementation Tasks"의 기존 작업에 들어갔다. 새 작업 목록은 따로 두지 않는다(목록 둘 방지).

- A1(R1, NT 핸들 함수) → T1·T6. A2(R2) → T5·T6·T10. A3(R3, D5) → T3. A4(R4, D6) → T3·T4.
- A5(매니페스트 위치) → T2·T4. A6(DB 갱신 실패) → T2·T4. A7(대화상자 스레드) → T5.
- C1(엄격한 재판정) → T4. C2(오류 구분) → T1·T4. C3(`repo_inside` 이름) → T3.
- P1(완전 삭제 진행) → T6·T8. P2·P3(측정) → T9.

### Completion summary

- Step 0: Scope Challenge — scope accepted as-is
- Reality rows: 범위 점검 발견 2건(사실 정정), unverified premises 1(T1 실험: 공유 삭제로 열린 파일이 있는 디렉터리 rename)
- Architecture Review: 7 issues found
- Code Quality Review: 3 issues found
- Test Review: diagram produced, 2 gaps identified
- Performance Review: 3 issues found
- NOT in scope: written
- What already exists: written
- TODOS.md updates: 0 items proposed to user
- Failure modes: 0 critical gaps flagged
- Unresolved decisions: 0 in this review
- Outside voice: codex not installed, native Claude Plan fallback unavailable (5분 안에 완성된 보고 없음)
- Parallelization: 3 lanes, 2 parallel / 1 sequential (실제 진행은 순서대로)
- Lake Score: 0/2 (D3·D5, 고른 안은 9/10이고 10/10 안이 없었음)

## GSTACK REVIEW REPORT

| Review | Trigger | Why | Runs | Status | Findings |
|--------|---------|-----|------|--------|----------|
| CEO Review | `/plan-ceo-review` | Scope & strategy | 0 | — | — |
| Outside Review | codex (not installed) → native Claude Plan fallback, eng review | Independent 2nd opinion | 1 | unavailable | 5분 안에 완성된 보고 없음 |
| Eng Review | `/plan-eng-review` | Architecture & tests (required) | 1 | ISSUES OPEN | 15 issues, 0 critical gaps (모두 계획에 반영, 결정 R1~R4 승인) |
| Design Review | `/plan-design-review` | UI/UX gaps | 0 | — | 사용자가 건너뜀(Q4, DESIGN.md를 따름) |
| DX Review | `/plan-devex-review` | Developer experience gaps | 0 | — | — |

- **OUTSIDE COVERAGE:** codex, plan-review, unavailable(Codex 설치 안 됨, native Plan fallback이 5분 안에 끝나지 않음), findings 없음.
- **VERDICT:** 깨끗이 통과한 리뷰 없음. Eng Review는 발견 15건이 모두 계획에 반영되어 열린 결정은 없으나 기록상 issues_open — eng review required 표시는 구현 착수를 막지 않음(사용자 Q4: eng 리뷰 뒤 구현).

NO UNRESOLVED DECISIONS
