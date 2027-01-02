# M6 다듬기 — 구현 계획

> **상태: 계획과 eng 리뷰 끝(2027-01-01), 구현 전.** SPEC v1.16 개발 단계 M6. 브랜치 `m6-polish`. 위임 실행이다. 사용자가 정한 것은 "사용자 결정", 그 밖의 일상 결정은 "정한 것"에 적는다.

## 목표와 범위

SPEC M6 "다듬기: 필터, 경고 모달, '직접 할 일' 카드, 설치 파일 빌드" 중 남은 것을 한다.

- 필터(요약 띠의 칸 필터)와 경고 모달은 M3~M5에서 끝났다. 이번에는 손대지 않는다.
- **"직접 할 일" 카드:** "공식 도구로 정리"(2)와 "앱 제거로 해결"(3) 칸의 행, 가상 디스크 행은 지금 한 줄 근거만 보인다. 행에 [정리 방법]을 두고, 누르면 그 항목을 정리하는 방법(설정 화면 열기, 복사할 명령, 주의)을 카드로 보인다. 앱은 아무것도 실행하지 않는다(SPEC 안전 규칙: 명령어와 설명만).
- **설치 파일:** 사용자별 설치(NSIS, 관리자 권한 없음).

**하지 않는 것:** release gate(공개 배포 전 한 줄씩 설명과 확인), GitHub Releases 게시, 노트북 L8 검증, AI 하위 폴더 사슬 줄이기(M5 남긴 것).

## 사용자 결정 (2027-01-01)

- **U1 release gate는 공개할 때로 미룬다.** M6는 카드와 설치 파일까지 하고 소유자 PC에서 쓴다. 공개하기로 정하면 그때 gate를 하고, 확인 전에는 배포하지 않는다. SPEC M6 완료 기준을 그에 맞춰 나눈다.
- **U2 설치 파일은 사용자별 설치(NSIS).** 관리자 창(UAC) 없이 `%LOCALAPPDATA%\ClearCache`에 설치된다(설치 확인에서 확인한 Tauri 기본값, 아래 "설치 확인"). msi는 만들지 않는다.

## 정한 것 (위임 범위)

- **D1 할 일 종류는 Rust가 정한다.** 행마다 `FlatNode.task: Option<Task>`(없으면 직렬화 안 함, M2 골든 그대로). 종류와 정하는 곳:
  - `windows_old`: 드라이브 루트의 `Windows.old`, `Windows.old.*` (지금 `system_item`이 `official_tool`로 둠)
  - `component_store`: `Windows\WinSxS` 아래
  - `update_downloads`: `Windows\SoftwareDistribution\Download` 아래
  - `windows_temp`: `Windows\Temp` 아래
  - `crash_dumps`: `Windows\Minidump`, `Windows\LiveKernelReports` 아래, `Windows\MEMORY.DMP`
  - `hibernation`: 드라이브 루트 `hiberfil.sys`
  - `uninstall_app`: 처리 방식이 `uninstall_app`인 행(Program Files 아래, `%LOCALAPPDATA%\Programs` 규칙)
  - `virtual_disk`: 자기 자신이 가상 디스크라 보호된 행(`Self_(VirtualDisk)`, `.vhdx` 파일 행). 가상 디스크를 **품은** 폴더는 그 파일 행을 펼치면 보이므로 따로 달지 않는다(사용자 폴더까지 모두 달리는 것을 막음).
  - 종류는 `system_item`과 같은 경로 판정 한 곳에서 나온다(두 벌을 두지 않음).
- **D2 카드 내용은 화면이 가진다**(`src/lib/tasks.ts`, 종류별 제목·왜·단계·주의). Rust는 종류만 정한다. 단계는 두 가지뿐이다.
  - 설정 열기: [설정 열기] → `open_settings(page)`. `page`는 열거형(`storage`, `storage_recommendations`, `apps_features`)이고 Rust가 고정 주소(`ms-settings:storagesense`, `ms-settings:storagerecommendations`, `ms-settings:appsfeatures`)로 바꿔 연다. 주소 문자열은 화면에서 오지 않는다. 주소는 Microsoft 문서 "Launch Windows Settings"로 확인했다.
  - 명령 복사: 명령 글자와 [복사]. 앱은 실행하지 않는다. "관리자 터미널에서 실행" 같은 조건을 함께 적는다. 가상 디스크 명령에는 그 파일 경로가 들어간다(작은따옴표 안, 작은따옴표는 두 번).
- **D3 카드 내용(요지):**
  - `windows_old`: 설정 > 시스템 > 저장소 > 임시 파일 > "이전 Windows 설치". [설정 열기: 저장소]. 주의: 지우면 이전 버전으로 되돌릴 수 없음.
  - `component_store`: 관리자 터미널 `Dism.exe /Online /Cleanup-Image /StartComponentCleanup`. 주의: 크기 표시는 하드 링크 때문에 실제보다 크게 보임, 이 폴더를 직접 지우면 Windows가 망가짐.
  - `update_downloads`: 저장소 > 임시 파일 > "Windows 업데이트 정리"·"배달 최적화 파일". [설정 열기: 저장소].
  - `windows_temp`: 저장소 > 임시 파일 > "임시 파일". [설정 열기: 저장소].
  - `crash_dumps`: 저장소 > 임시 파일 > "시스템 오류 메모리 덤프 파일"(없으면 디스크 정리 `cleanmgr` > 시스템 파일 정리). [설정 열기: 저장소].
  - `hibernation`: 관리자 터미널 `powercfg /h off`. 주의: 최대 절전과 빠른 시작이 꺼짐, 되돌리기 `powercfg /h on`.
  - `uninstall_app`: [설정 열기: 앱] 설정 > 앱 > 설치된 앱에서 그 앱을 제거.
  - `virtual_disk`: WSL이면 `wsl --shutdown` 뒤 관리자 PowerShell `Optimize-VHD -Path '<경로>' -Mode Full`(Hyper-V 모듈이 있는 Pro 이상), 없으면 `diskpart`의 `compact vdisk`. Docker Desktop이면 그 앱의 설정(리소스 > 디스크 이미지)이나 `docker system prune`. 주의: 파일을 직접 지우면 그 안의 배포판·컨테이너가 모두 사라짐.
  - 모든 카드 끝: "ClearCache는 이 작업을 대신 하지 않습니다. 정리한 뒤 다시 스캔하세요."
- **D4 화면:** 판정 칸의 근거 줄 아래에 [정리 방법](작은 글자 버튼). 누르면 `TaskDialog`(초점 [닫기], Esc). 복사는 `navigator.clipboard.writeText`, 성공하면 버튼이 "복사함"으로 바뀌고 실패하면 "복사하지 못했습니다. 글자를 직접 선택해 복사하세요." 행이 선택 불가여도 [정리 방법]은 누를 수 있다(체크와 무관).
- **D5 설치 파일:** `tauri.conf.json`의 `bundle.targets = ["nsis"]`, `bundle.windows.nsis.installMode = "currentUser"`. (계획 때는 설치 위치를 `%LOCALAPPDATA%\Programs\ClearCache`로 적었으나 틀렸다. 아래 "설치 확인".) 앱 매니페스트는 지금처럼 `asInvoker`.
- **D6 SPEC:** 4절에 카드, 1-1 (2)(3)에 [정리 방법], 기술 스택·개발 단계 M6 완료 기준(설치 파일까지, release gate는 "공개 배포" 단계로), 개정 이력 v1.17.

## 흐름

```
스캔 ─ judge(verdict) ─ tasks::of(ctx, path, verdict) ─ FlatNode.task
화면 ─ 행.task 있음 → [정리 방법] ─ TaskDialog(lib/tasks.ts 내용)
        ├ [설정 열기] ─ open_settings(page: 열거형) ─ ShellExecuteW("ms-settings:…")
        └ [복사] ─ navigator.clipboard (앱은 실행 안 함)
```

## 작업 목록

- [x] **M0** 계획과 eng 리뷰(아래).
- [x] **M1 (Rust)** `Task` 열거형과 `tasks::of`, `FlatNode.task`. 경로 판정은 `system_item`과 한 함수. 테스트: 종류 표(경로 대소문자, `Windows.old.000`, 다른 드라이브 문자의 Windows 폴더, `hiberfil.sys`는 루트에서만, `Program Files` 아래, `%LOCALAPPDATA%\Programs` 규칙 행, `.vhdx` 파일 행, 가상 디스크를 품은 폴더는 없음, 보통 행은 없음), M2 골든 그대로.
- [x] **M2 (Rust)** `open_settings(page)` 커맨드, 주소 표 테스트, 커맨드 인자 표(`page: SettingsPage`).
- [x] **M3 (화면)** `lib/tasks.ts`, `TaskDialog`, 판정 칸 [정리 방법]. Vitest: 종류마다 카드가 있음, 가상 디스크 명령의 경로 따옴표, 복사 성공·실패 문구, 초점·Esc, [설정 열기]가 열거형만 보냄.
- [ ] **M4** NSIS 사용자별 설치 빌드. 소유자 확인(설치·실행·제거)은 소유자에게 묻고 한다.
- [x] **M5** 감사, 고침, SPEC v1.17, main 합치기.

## Eng 리뷰 (2027-01-01, 인라인)

| # | 발견 | 근거 | 정한 것 |
| --- | --- | --- | --- |
| E1 | (8/10) 카드가 명령을 "실행"처럼 보이면 SPEC 안전 규칙(공식 도구는 명령과 설명만, 관리자 권한으로 아무것도 실행하지 않음)을 어긴다 | SPEC 1-1 (2), 안전 규칙 끝 | 버튼은 [복사]와 [설정 열기]뿐. 실행 버튼, PowerShell 호출, `runas` 없음. 테스트가 카드의 버튼 이름을 고정 |
| E2 | (7/10) 주소를 화면에서 받으면 "경로·문자열을 받는 커맨드 없음" 경계가 깨진다 | 아키텍처 경계, `SIGNATURES` | `open_settings(page: SettingsPage)`, 열거형 세 값만. 주소는 Rust 상수 |
| E3 | (6/10) 종류 판정을 따로 만들면 `system_item`과 어긋난다(예: Windows 폴더가 D:일 때) | `rules/mod.rs:211` `system_item`/`system_action` | 경로 판정 함수 하나가 (처리 방식, 종류)를 같이 돌려준다 |
| E4 | (6/10) 가상 디스크를 품은 모든 상위 폴더에 카드가 붙으면 사용자 폴더까지 "정리 방법"이 뜬다 | `Contains(VirtualDisk)`는 위로 전파 | 자기 자신이 가상 디스크인 행만 |
| E5 | (5/10) 새 필드가 M2 골든 출력을 바꾼다 | `scan/tests_m2_golden.rs` | 없으면 직렬화하지 않음 |
| E6 | (5/10) 복사 명령의 경로에 작은따옴표가 있으면 PowerShell 명령이 깨진다 | `'`가 든 폴더 이름 | 작은따옴표를 두 번 써서 감싼다. 테스트 |
| E7 | (4/10) NSIS 사용자별 설치 위치가 자기 규칙에 걸린다 | `rules.json` `local-programs-app` | 맞는 동작(앱 제거로 정리)으로 두고 SPEC에 적는다 |

테스트 그림:

```
M1 tasks::of ─ 종류 표(경로·대소문자·Windows.old.N·D: Windows·hiberfil 루트만·Program Files·Programs 규칙·vhdx 파일 행·품은 폴더 없음) · 골든 그대로
M2 open_settings ─ 열거형 → 주소 표 · 인자 표
M3 화면 ─ 카드 전부 있음 · 버튼은 복사/설정 열기/닫기뿐 · 경로 따옴표 · 복사 문구 · 초점·Esc
M4 빌드 ─ nsis currentUser 설치 파일 생성
```

구현 중 정한 것 (2027-01-01):

- 가상 디스크 보호(`Self_(VirtualDisk)`)는 `.vhdx` 파일이 아니라 그 파일을 담은 폴더 행에 붙는다(`scan/walk.rs` 파일 보호). 행에 디스크 파일 이름이 없으므로 카드 명령은 폴더 안의 `.vhdx`·`.vhd`를 찾아 줄인다: `Get-ChildItem -LiteralPath '<폴더>' -File | Where-Object Extension -in '.vhdx','.vhd' | ForEach-Object { Optimize-VHD -Path $_.FullName -Mode Full }`. E6의 따옴표는 이 폴더 경로에 적용하고, PowerShell이 따옴표로 읽는 굽은 작은따옴표(‘ ’ ‚ ‛)도 두 번 쓴다. diskpart는 파일 경로가 필요해 설명 글로만 둔다. `.vmdk`·`.vdi`·`.qcow2`는 그 프로그램의 압축 기능을 안내한다.
- `SettingsPage`는 `storage`·`apps_features` 두 값. D3의 어떤 카드도 "정리 권장 사항"을 쓰지 않아 `storage_recommendations`는 뺐다(테스트가 그 이름을 거부하는지 확인).
- 구성 요소 저장소 카드는 정리 전에 `/AnalyzeComponentStore`로 실제 줄일 크기를 먼저 보게 한다(크기 표시가 하드 링크 때문에 부풀려 보이므로).

실패 경로: 설정이 안 열림 → "설정을 열지 못했습니다"(카드 안 한 줄). 복사 실패 → 직접 선택 안내. 둘 다 파일에 영향 없음.

## 감사 (2027-01-01, 인라인)

변경이 작아(Rust 종류 판정 한 함수, 커맨드 하나, 화면 카드 하나) 별도 감사 에이전트 없이 직접 훑었다. 본 것: 판정 뒤에 행의 처리 방식을 바꾸는 곳(`mark_inside`, AI 반영), 가상 디스크 보호가 실제로 붙는 행, 커맨드 인자 경계, 카드 버튼, 복사·설정 실패 경로, 릴리스 빌드 경고.

| # | 발견 | 정한 것 |
| --- | --- | --- |
| A1 | (중) 설치된 앱의 설치 폴더 안쪽 행은 판정 뒤 `mark_inside`가 "앱 제거" 칸으로 옮기는데 카드 종류가 비어 [정리 방법]이 없었다 | `mark_inside`가 `task = uninstall_app`도 넣는다. `tests_apps`의 설치 폴더 검사에 단언 추가 |
| A2 | (하) 클립보드 API가 아예 없으면 `writeText`가 거부가 아니라 바로 예외를 던져 실패 문구가 안 떴다 | 복사를 `Promise.resolve().then(...)`으로 감싼다. 바로 던지는 복사 함수로 테스트 |
| A3 | (참고) 가상 디스크 카드가 실제 스캔에서 디스크가 든 폴더에만 붙는지 끝에서 끝 테스트가 없었다 | `m6_virtual_disk_card_only_on_the_disk_folder` 추가 |
| A4 | (참고) Windows 10은 시작 단추 메뉴가 [Windows PowerShell(관리자)]다 | 관리자 터미널 안내에 같이 적는다 |
| A5 | (참고) AI가 판정을 바꾸는 행은 카드가 남을 수 있는가 | AI 후보는 `quarantine`·"모름" 행뿐이라 카드가 있는 행은 후보가 아니다. 그대로 |
| A6 | (참고) 릴리스 빌드 경고 1개 | 링커가 `.lib`/`.exp`를 만든다는 안내(`linker_messages`). 코드 문제 아님 |

M4 빌드: `npx tauri build`가 `src-tauri/target/release/bundle/nsis/ClearCache_0.1.0_x64-setup.exe`(약 2.6 MB)를 만들었다. 설치·실행·제거 확인은 소유자 PC에 설치하는 일이라 소유자에게 묻고 한다.

## 설치 확인 (2027-01-02, 소유자 PC)

- 소유자가 `ClearCache_0.1.0_x64-setup.exe`를 설치했다. 설치 위치는 `%LOCALAPPDATA%\ClearCache`였다(HKCU Uninstall 키의 `InstallLocation`). Tauri NSIS 사용자별 설치의 기본값(`$LOCALAPPDATA\${PRODUCTNAME}`)이고, 계획의 `Programs` 아래가 아니었다.
- 이 폴더는 앱이 전부터 쓰던 기록 폴더(`clearcache.db`, `clearcache-debug.db`, `ai-cache.db`, `logs`)와 같다. 제거 프로그램(`target/release/nsis/x64/installer.nsi`의 `Section Uninstall`)은 `clearcache.exe`와 `uninstall.exe`만 지우고 폴더는 비었을 때만 지운다(`RMDir`, `/r` 없음). "앱 데이터 삭제" 체크는 `com.clearcache.app` 폴더만 지운다. 그래서 제거해도 격리 기록은 남는다.
- 발견 A7(중, 설치 전부터 있던 빈틈): `%LOCALAPPDATA%\ClearCache`는 앱 데이터 후보에서 건너뛰는 이름(`apps.json` `skip`)이라 설치 폴더로 막히지 않았고, 규칙에도 없어 "모름"으로 고를 수 있었다. 실행 중인 DB는 잠겨 "사용 중"으로 거부되지만 로그나 AI 캐시는 옮겨질 수 있었다. 고침: 보호 사유 `Reason::AppFolder`(그 폴더와 안의 모든 항목, "건드리면 안 됨"). 상위 폴더는 스캔이 보호를 위로 올려 막는다. 경로 검사에서 상위 폴더에 "포함"을 붙이면 사용자 폴더·드라이브 루트의 표시가 바뀌어 넣지 않았다. 테스트: `m6_own_app_folder_and_what_holds_it`, `m6_own_app_folder_is_protected_in_a_scan`.
- 소유자 요청: 이름 열 제목을 누르면 이름순, 다시 누르면 크기순(`nextSort`).
- `ClearCache` 폴더는 약 7 MB라 1 GB 기준 아래로 묶여 표에 행이 없다. 화면으로는 A7을 볼 수 없고 위 테스트로 확인한다.
- 고친 빌드로 다시 설치하면(같은 위치에 덮어씀) 그 빌드에서 확인한다. 실행·제거 확인은 남았다.
