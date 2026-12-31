# 잔여 앱 데이터 찾기 (M4b) — 구현 계획

> **상태: L0~L7 구현과 감사 반영 끝(2026-12-30, 아래 "구현 기록"·"M4b 감사 반영", 감사 `docs/audits/2026-12-30-m4b.md`). L8은 소유자 PC 통과(2027-01-01)와 SPEC v1.15 반영까지 끝났고 노트북 확인이 남음. M4(격리함) 다음, M5(AI) 전에 한다.** 사용자 요청(2026-12-28): "AppData\Local이나 LocalLow에 게임을 설치했다가 지워도 데이터 폴더가 남는다. 그런 것도 구별해서 지울 수 있게." 이 문서는 구별에 필요한 것 전부(설치 목록 수집, 이름 맞추기, 판정, 화면, 격리 직전 재검사)와 조심할 점을 정한다. 시작하기 전에 eng 리뷰(`/plan-eng-review`)를 한 번 거친다.

## 목표와 범위

**목표**: 사용자 AppData 안의 앱 데이터 폴더마다 "지금 설치된 앱의 것인지"를 근거와 함께 보여 준다.

| 표시 | 뜻 | 선택 |
| --- | --- | --- |
| **설치됨: <앱 이름>** | 설치 목록에서 이 폴더의 주인을 찾았다 | 지금과 같음("모름", 경고 모달) |
| **설치 흔적 없음** | 확인한 설치 목록 어디에도 없고, 오래 바뀌지 않았고, 앱 실행 파일도 없다 | 지금과 같음("모름", 경고 모달). 기본 체크하지 않음 |
| **판단 못함: <이유>** | 이름이 일반적이거나, 설치 목록 일부를 읽지 못했거나, 최근에 바뀌었다 | 지금과 같음 |
| **설치된 앱의 설치 폴더** | 설치 위치(`InstallLocation` 등)가 이 폴더이거나 이 안에 있다 | **선택 불가**, "앱 제거" 칸(`uninstall_app`) |

**하지 않는 것**
- "안전"이나 "아마 안전"으로 올리지 않는다. 잔여 데이터에는 게임 세이브와 설정이 들어 있을 수 있다. 등급은 언제나 "모름"이고 기본 체크하지 않는다.
- 레지스트리 정리, 앱 제거 실행, 다른 사용자 프로필, 관리자 권한은 하지 않는다.
- 실제로 비우는 일은 M4 격리함만 한다. 이 기능은 판정과 표시만 더한다.

**근본 원칙: 이 기능은 지금보다 위험하게 만들지 않는다.** 지금도 규칙에 없는 AppData 폴더는 "모름"으로 경고를 보고 고를 수 있다. 이 기능은 (가) 근거 한 줄을 더하고, (나) 1 GiB 미만 후보 폴더도 행으로 보이게 하며(새로 생기는 행은 모두 "모름"이라 경고 모달을 거친다, 감사 P-5), (다) 설치 폴더와 그것을 품은 상위를 **더 막을** 뿐이다. 판정이 틀려도 지금보다 위험해지지 않게 하는 것이 설계의 기준이다. 다만 "설치 흔적 없음"이라는 말 자체가 사용자의 판단을 끌어당기므로, 그 표시는 아래 조건을 모두 만족할 때만 쓴다.

## 판정 순서와 기존 규칙과의 관계

SPEC "판정 우선순위"(안전 규칙 → 규칙 DB → AI → 모름)는 그대로 둔다. 이 기능은 우선순위의 새 단계가 아니다. 판정이 끝난 뒤 붙는 **주석**(`app_link`)이고, 등급·처리 방식·칸을 바꾸지 않는다. 예외는 "설치 폴더" 하나뿐이다. 이것은 더 막는 방향이라 우선순위와 부딪히지 않는다.

- **대상은 판정 출처가 `none`(규칙에 없는 "모름")이거나 `ai`(M5)인 폴더뿐이다**(감사 P-3). 안전 규칙이나 규칙 DB가 판정한 폴더(npm-cache, Temp, `Packages`, 브라우저 프로필, pnpm 저장소 등)에는 주석을 달지 않는다. 규칙이 이미 더 정확하게 알고 있기 때문이다.
- 보호 사유가 하나라도 있는 폴더(S2 전파 포함)는 어떤 표시도 달지 않는다. 화면에는 지금처럼 보호 이유만 보인다.
- "설치 폴더" 차단은 새 차단 이유(`Blocked::InstalledApp`)다. **보호 사유처럼 상위로 전파한다**(감사 P-1): 설치 폴더를 품은 회사 폴더와 그 위(`AppData\LocalLow` 등)는 칸은 그대로 두고 선택만 막는다(D13의 `Contains`와 같은 방식, 이유 "안에 설치된 앱의 설치 폴더가 있음"). 칸은 SPEC 1-1의 (3) "앱 제거"이고 [앱 제거 화면 열기](`ms-settings:appsfeatures`)를 안내한다. 이미 `%LOCALAPPDATA%\Programs\*`가 같은 칸이므로 화면 모델은 그대로다. 비교는 주석 단위만이 아니라 인벤토리의 모든 설치 위치(실행 중 프로그램 제외)와 모든 행 사이에서 한다. 단위가 아닌 작은 런처 폴더, 규칙이 판정한 폴더, 회사 폴더 자신도 위를 막는다(M4b 감사 P-1). 설치 폴더 안의 "모름" 행도 (3) 칸으로 옮겨 설치 폴더 행 하나로 접힌다(M4b 감사 P-4).
- M5 AI는 이 폴더들에 대해 `app_link` 결과를 **입력 사실로만** 받는다(상태와 확인한 소스 이름만 보내고, 설치된 앱 목록은 보내지 않는다). AI 판정은 "설치됨"이나 "설치 폴더"를 뒤집을 수 없다. **M5 요구사항(감사 P-3): 앱 데이터 후보 자리의 폴더는 AI도 "모름"보다 올리지 않는다.** 주석은 AI 판정 뒤에 붙이되, 출처가 `ai`여도 붙인다.

## 대상 폴더 (후보)

후보는 위치로만 정한다(이름으로 정하지 않음). 기준 폴더는 셸의 알려진 폴더로 얻는다(`paths::known_folder`, 환경 변수 아님).

| 기준 폴더 | 알려진 폴더 | 후보 단위 |
| --- | --- | --- |
| `%LOCALAPPDATA%` | `FOLDERID_LocalAppData` | 바로 아래 폴더. 그 폴더가 "회사 폴더"(아래)면 그 아래 폴더 |
| `AppData\LocalLow` | `FOLDERID_LocalAppDataLow`(새로 추가) | `<회사>\<제품>` 두 단계(Unity `persistentDataPath` 관례). 회사 폴더 자체도 요약으로 보여 줌 |
| `%APPDATA%`(Roaming) | `FOLDERID_RoamingAppData` | 바로 아래 폴더. 회사 폴더면 그 아래 |

- **회사 폴더**: 바로 아래에 폴더가 둘 이상 있고, 그 이름이 설치 목록의 `Publisher`와 맞거나, 기본 목록(`apps.json`의 `vendor_containers`)에 있는 폴더. 회사 폴더 자체에는 "설치 흔적 없음"을 달지 않는다. 자식마다 따로 판정하고, 회사 폴더에는 "N개 중 M개 설치 흔적 없음"이라는 요약만 보인다. 회사 폴더 행을 고르면 제품을 모두 함께 옮기므로, 늘 경고 모달을 띄우고 안의 앱 데이터 수(설치됨 포함)를 보여 준다. 안의 "설치 흔적 없음" 제품에 세이브가 있으면 강한 경고다(M4b 감사 P-2).
- **건너뛰는 폴더**(후보 아님, `apps.json`의 `skip`): OS·드라이버 회사(`Microsoft`, `Windows`, `Intel`, `NVIDIA`, `NVIDIA Corporation`, `AMD`, `Realtek` 등), Windows가 만드는 폴더(`Temp`, `Packages`, `Programs`, `ConnectedDevicesPlatform`, `D3DSCache`, `CrashDumps`, `VirtualStore`, `PlaceholderTileLogoFolder`, `Comms`, `Publishers` 등), 그리고 ClearCache 자신의 데이터 폴더.
- 기준 폴더 하나라도 얻지 못하면 그 기준 폴더 아래 후보는 만들지 않는다. 다른 기준 폴더는 그대로 진행한다. 안전 쪽이다: 표시가 없을 뿐 지금과 같다.
- **크기 기준과 노드 유지**: 지금 트리는 1 GiB 이상만 노드로 남긴다(D3). 잔여 데이터는 수백 MB가 흔하므로, 후보 자리의 폴더는 `min_bytes`(기본 100 MiB, 설정 가능) 이상이면 묶음 구성원처럼 노드로 남긴다.
  - **데이터 흐름(감사 P-4)**: walk는 설치 목록을 모르므로 기준 폴더 아래 **두 단계 모두**(바로 아래와 그 아래)를 후보 자리로 보고 `min_bytes` 이상이면 남긴다. tidy가 인벤토리로 회사 폴더를 정한 뒤 표시 단위를 고른다: 회사 폴더면 자식이 단위이고 회사 폴더는 요약만, 아니면 바로 아래 폴더가 단위이고 그 아래 후보 자리 노드는 일반 행으로 돌아간다(1 GiB 미만이면 지운다). 노드 수와 메모리는 검증 4-1처럼 두 단계 기준으로 잰다.
  - 남긴 행 때문에 모음 행(`SmallItems`)과 요약 띠 칸 배정(D24 선택 불가 몫 포함)이 바뀐다. L5 테스트에서 합계가 그대로인지와 칸 이동을 확인한다(감사 P-5).

## 설치 목록 (인벤토리)

스캔을 시작할 때 별도 스레드에서 한 번 모은다. 소스마다 결과는 `Ok(항목들)`, `Absent`(그 런처가 없음), `Failed(이유)`, `Partial(이유)` 중 하나다. **소스 상태는 항목만큼 중요하다.** "없다"고 말하려면 "찾아봤다"가 성공해야 하기 때문이다.

| 소스 | 읽는 곳 | 얻는 것 | 핵심/보조 |
| --- | --- | --- | --- |
| Uninstall 레지스트리 | `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall`(64비트·32비트 뷰 둘 다, `KEY_WOW64_64KEY`·`KEY_WOW64_32KEY`), `HKCU\…\Uninstall`(두 뷰) | `DisplayName`(MUI 문자열은 `RegLoadMUIStringW`), `Publisher`, `InstallLocation`, `DisplayIcon`, `UninstallString`, 키 이름 | **핵심** |
| 사용자별 앱 폴더 | `%LOCALAPPDATA%\Programs\*` | 폴더 이름, 안의 exe 이름 | **핵심** |
| Steam | `HKCU\Software\Valve\Steam\SteamPath` → `steamapps\libraryfolders.vdf` → 라이브러리마다 `appmanifest_*.acf` | `name`, `installdir`, 라이브러리 경로 | 있으면 핵심 |
| Epic | `%ProgramData%\Epic\EpicGamesLauncher\Data\Manifests\*.item`(JSON) | `DisplayName`, `AppName`, `InstallLocation` | 있으면 핵심 |
| GOG | `HKLM\SOFTWARE\WOW6432Node\GOG.com\Games\*` | `gameName`, `path`, `exe` | 있으면 핵심 |
| Ubisoft Connect | `HKLM\SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs\*` | `InstallDir` | 있으면 핵심 |
| 스토어 앱 | `HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages\*`(WinRT 대신, eng 리뷰 C1) | 패키지 이름, `DisplayName`(리소스 참조면 버림) | 보조(이름만) |
| 시작 메뉴 바로 가기 | `%APPDATA%\Microsoft\Windows\Start Menu\Programs`, `%ProgramData%\…\Start Menu\Programs`의 `.lnk`(`IShellLinkW`로 대상 풀기, 개수·시간 상한) | 바로 가기 이름, 대상 exe 경로 | 보조 |
| 패키지 관리자 | `%USERPROFILE%\scoop\apps\*`(+`%SCOOP%`), `%LOCALAPPDATA%\Microsoft\WinGet\Packages\*`, `%ProgramData%\chocolatey\lib\*` | 폴더 이름 | 보조 |
| 실행 중 프로세스 | Toolhelp32 + `QueryFullProcessImageNameW` | exe 경로·이름 | 보조(포터블 앱 단서) |

- **핵심 소스**는 "설치 흔적 없음"을 말하는 데 필요하다. 핵심 소스 하나라도 `Failed`나 `Partial`이면 그 스캔에서는 **"설치 흔적 없음"을 하나도 달지 않는다.** 모두 "판단 못함: 설치 목록 일부를 읽지 못함(Steam 라이브러리 E:\ 연결 안 됨)"이 된다. 보조 소스의 실패는 "설치됨" 근거가 줄 뿐이므로, 상태를 요약에만 적는다.
- **지원하지 않는 런처 감지**: Battle.net(`%ProgramData%\Battle.net`), EA app(`%ProgramData%\EA Desktop`), Riot(`%ProgramData%\Riot Games`), Rockstar, itch(`%APPDATA%\itch`), Xbox(`XboxGames` 폴더) 같은 런처가 있으면 그 런처로 설치한 게임은 확인할 수 없다. 이때 "설치 흔적 없음"은 그대로 달되 문구를 "확인한 설치 목록에 없음(확인 못 한 런처: Battle.net)"으로 바꾼다. 경고 모달에도 같은 줄을 넣는다. 지원 런처를 늘리는 일은 `apps.json`과 소스 모듈을 더하는 것으로 끝나게 만든다. 감지는 폴더 몇 개를 보는 일이라 마감과 관계없이 늘 한다(M4b 감사 P-5).
- **잘못된 설치 위치 거르기**(R2-15 확장): `InstallLocation`·`DisplayIcon`·`UninstallString`에서 얻은 폴더는 다음 경우 버린다. 드라이브 루트, 사용자 폴더 루트, 기준 폴더 자체(`%LOCALAPPDATA%`·`%APPDATA%`·LocalLow·`Program Files`), `C:\Windows` 아래(`Installer\{GUID}`, `System32\msiexec.exe` 포함), 공유 회사 상위 폴더(바로 아래에 다른 앱 설치 위치가 둘 이상인 폴더). 잘못 설치한 앱이 `InstallLocation = C:\`를 적어도, 모든 폴더가 "설치 폴더"로 막히거나 엉뚱하게 이어지지 않게 하기 위해서다. 버린 개수는 요약에 남긴다.
- 경로 값은 `REG_EXPAND_SZ`를 펼치고, 따옴표와 인자(`"C:\x\app.exe",0`, `/uninstall`)를 떼고, `paths::resolve`(8.3 펼침, `\\?\Volume{…}` → 드라이브 문자)로 바꾼 뒤 `CanonPath`로 비교한다. 해석하지 못한 값은 그 항목의 경로 근거만 버린다. 이름 근거는 남긴다.
- **시간 상한**: 인벤토리 전체는 5초 안에 끝나야 한다. 넘으면 남은 소스를 `Failed(시간 초과)`로 둔다. 바로 가기 풀기는 최대 2,000개, 1초다. 스캔(walk)이 인벤토리를 기다리지 않게 둘을 나란히 돌린다. 격리 직전 재수집도 따로 스레드에서 돌리고 5초까지만 기다린다. 늦으면 `Failed(시간 초과)`라 "설치 흔적 없음"이었던 행만 거부된다(M4b 감사 P-6).
- **게임 설치 폴더의 이름**: Steam·Epic·GOG·Ubisoft 항목은 설치 폴더 맨 위의 실행 파일 이름과, 안에 `Binaries`가 있는 폴더 이름(Unreal 프로젝트, 예: Satisfactory의 `FactoryGame`, Palworld의 `Pal`)을 더한다. Unreal 게임은 데이터를 `%LOCALAPPDATA%\<프로젝트>`에 두기 때문이다. 설치 폴더를 읽지 못하면 그 소스는 `Partial`이다(M4b 감사 P-3).
- **결과를 오래 늦추지 않는다(감사 P-6, eng 리뷰 A1로 바꿈)**: walk가 끝났을 때 인벤토리가 아직이면 **인벤토리의 마감(스캔 시작 + 5초)까지만** 기다린다. 마감을 넘기면 남은 소스는 `Failed(시간 초과)`이고, "설치 흔적 없음"과 설치 폴더 차단 없이 결과를 보인다(지금과 같은 상태). 늦은 이벤트(`AppLinks`)와 선택 재차단은 만들지 않는다.
- **필요한 스캔에서만 모은다(eng 리뷰 A2)**: 스캔 루트가 기준 폴더 하나라도 품거나 그 안일 때만 모은다.

## 이름 맞추기

잘못 판정하는 방향은 둘이다. 그 비용이 다르므로 규칙은 한쪽으로 기운다.
- **잘못된 "설치됨"**(남은 데이터를 설치된 것으로 봄): 표시만 덜 유용해진다. 지금과 같다.
- **잘못된 "설치 흔적 없음"**(쓰는 앱의 데이터를 남은 것으로 봄): 사용자가 쓰는 데이터를 비울 수 있다. **이것을 막는 것이 목표다.**

그래서 비슷하기만 해도 "설치됨"으로 본다. "설치 흔적 없음"은 아무 단계에서도 맞지 않을 때만 쓴다.

1. **정규화**(`apps::names::normalize`, 비교용으로만 쓰고 경로 비교에는 쓰지 않음): NFKC, 소문자, 공백·구두점·`_`·`-` 제거, 버전(`v1.2`, `2024`, `(64-bit)`, `x64`), 회사 접미사(`Inc`, `Ltd`, `LLC`, `Corp`, `Corporation`, `Co`, `GmbH`, `Studios`, `Studio`, `Games`, `Entertainment`, `Software`, `Interactive`, `주식회사`, `(주)`)를 뗀다. 접미사를 떼고 3자 미만이 되면 떼기 전 이름을 쓴다.
2. **경로 일치(가장 강함)**: 항목의 설치 위치가 후보 폴더와 같거나 그 안에 있으면 → **설치 폴더**(선택 불가). 후보 폴더가 설치 위치 안에 있어도 같다. 실행 중 프로세스의 exe가 후보 안에 있으면 → "설치됨(실행 중)".
3. **이름 일치**: 후보 이름(LocalLow는 회사와 제품 각각, 제품 우선)과 항목의 토큰(`DisplayName`, `Publisher`, `installdir`, `AppName`, 설치 위치의 마지막 두 마디, exe 기본 이름, 바로 가기 이름, 패키지 이름) 사이에서 하나라도 만족하면 "설치됨"이다.
   - 정규화한 이름이 같다.
   - 한쪽이 다른 쪽을 포함하고, 짧은 쪽이 4자 이상이다(`code` ⊂ `microsoftvisualstudiocode`).
   - 단어 집합(3자 이상 단어)의 겹침이 0.5 이상이다.
   - 회사만 맞고 제품이 다른 경우(LocalLow `<회사>\<다른 제품>`)는 "설치됨"이 아니라 "판단 못함: 같은 회사의 다른 앱이 설치됨"으로 둔다. 같은 회사 앱이 데이터를 함께 쓰는 경우가 있기 때문이다.
4. **이름이 판단 재료가 못 되는 경우 → 판단 못함**: GUID·16진수·해시 모양, 글자가 3자 미만, 일반 이름(`apps.json`의 `generic`: `cache`, `logs`, `temp`, `data`, `updater`, `crashpad`, `CrashReports`, `SquirrelTemp`, `fontconfig`, `Unity`, `UnrealEngine`, `Downloaded Installations` 등).
5. **한글·현지화 이름**: 폴더는 영어인데 `DisplayName`은 한국어인 경우(`Nexon` 대 `넥슨`)는 이름으로 맞출 수 없다. 이것이 가장 위험한 실패 경로다. 그래서 아래 "추가 확인"(최근 변경, 실행 파일)을 꼭 거치고, `apps.json`에 흔한 한국어·영어 회사 이름 짝(`aliases`)을 둔다. 짝 목록은 내장 데이터라 버전과 출처를 남긴다.

**추가 확인(셋 다 통과해야 "설치 흔적 없음")**
- **오래 바뀌지 않음**: 후보 안 파일의 가장 최근 수정 시각(스캔이 이미 모으는 `last_modified`)이 `idle_days`(기본 90일)보다 오래됐다. 최근에 바뀌었다면 무언가가 쓰고 있다는 뜻이다(포터블 앱, 다른 이름으로 설치된 앱). 그러면 "판단 못함: 최근 N일 안에 바뀜"이 된다. 수정 시각을 못 읽은 파일이 있으면 통과하지 않는다.
- **실행 파일 없음**: 후보 안에 `.exe`·`.dll`·`.sys`·`.msi`가 하나도 없다. 있으면 데이터 폴더가 아니라 앱 자체(포터블·자체 업데이트 앱)일 수 있으므로 "판단 못함: 실행 파일이 들어 있음"이다. walk가 후보 자리마다 이 수를 센다(`top_exts`는 상위 몇 개뿐이라 쓰지 않는다).
- **링크·동기화·보호 없음**: 후보 자체가 리파스 포인트가 아니고(S9), 동기화 루트 안이 아니며, 보호 사유가 없다(이미 대상에서 빠져 있지만 판정 함수가 다시 확인한다).

## 세이브 파일 경고

"설치 흔적 없음" 폴더에서도 게임 세이브는 사용자에게 가장 아까운 데이터다. 다시 설치하면 이어서 할 수 있기 때문이다.
- walk가 후보마다 세이브로 보이는 파일 수를 센다: 이름에 `save`가 든 파일·폴더, 확장자 `.sav`·`.save`·`.sl2`·`.ess`, 폴더 `Saved\SaveGames`·`SaveData`·`saves`·`Profiles`.
- 하나라도 있으면 경고 모달을 **강한 경고**(T12의 "직접 확인했습니다" 체크)로 바꾸고 "세이브로 보이는 파일 N개(예: …)"를 보여 준다. 없어도 보통 경고에 "게임 세이브나 설정이 들어 있을 수 있습니다. 클라우드 저장을 쓰는지 확인하세요"를 넣는다.
- Unity `PlayerPrefs`는 파일이 아니라 레지스트리(`HKCU\Software\<회사>\<제품>`)에 있으므로 폴더를 비워도 남는다는 점은 안내만 한다. 레지스트리는 건드리지 않는다.

## 화면

- **표시 위치**: 판정 배지는 그대로 "모름"이다. 근거 줄에 이유를 쓴다. "설치 흔적 없음: 확인한 설치 목록(레지스트리·Steam·Epic)에 없고 143일 동안 바뀌지 않았습니다. 게임 세이브가 있을 수 있습니다."
- **모음 구역 "설치 흔적 없는 앱 데이터"**: 규칙 묶음 구역 옆에 N개와 합계(GB)를 보여 준다. 묶음과 같은 나눠 보여 주기를 쓴다(200개씩).
  - **묶음 체크(한 번에 고르기)는 막는다**(`aria-disabled`, "하나씩 확인해서 고르세요"). 한 번 눌러 수십 개의 남의 데이터를 고르는 실수를 막기 위해서다. 행마다 체크와 경고 모달을 거친다.
  - 자동 체크(3B)에는 절대 넣지 않는다.
  - **"이번 스캔 동안 다시 묻지 않기"는 이 행들에 적용하지 않는다**(감사 P-2). 주석이 붙은 행(설치 흔적 없음, 판단 못함)은 그 설정이 켜져 있어도 늘 경고 모달을 띄우고, 모달에는 "다시 묻지 않기"를 두지 않는다. 그 설정을 켠 다른 "모름" 행 때문에 세이브 안내가 사라지지 않게 하기 위해서다. 회사 폴더 행과, 주석 단위 안에 따로 남은 "모름" 행도 같다. 단위 안의 행은 단위의 주석과 세이브 경고를 따른다(M4b 감사 P-2).
- **요약 줄**: 표 위 안내 줄에 소스 상태를 보여 준다. "설치 목록: 레지스트리 ✓ · Steam ✓ · Epic 없음 · GOG 없음 · 확인 못 한 런처: Battle.net". 핵심 소스가 실패했으면 "설치 목록 일부를 읽지 못해 '설치 흔적 없음' 판단을 멈췄습니다(이유)".
- **설치 폴더**: "앱 제거" 칸, "설치된 앱 <이름>의 설치 폴더입니다. 앱 제거 화면에서 지우세요."
- 툴팁: 맞춘 근거(어느 소스의 어느 이름과 맞았는지), 확인한 소스, 마지막 변경일.
- 문구 원칙: "사용 안 함", "삭제된 앱", "지워도 됨"이라고 쓰지 않는다. 확인한 사실("목록에 없음", "N일 동안 바뀌지 않음")만 쓴다(설계 문서 R2-14와 같은 원칙).

## 격리 직전 재검사 (M4 S3에 더함)

스캔과 격리 사이에 사용자가 게임을 다시 설치할 수 있다.
- 후보 폴더를 격리하기 직전에 인벤토리를 다시 모은다(항목마다가 아니라 격리 요청마다 한 번).
- 고를 때 "설치 흔적 없음"이나 "판단 못함"이었는데 지금 "설치됨"이나 "설치 폴더"면 격리를 거부하고 이유를 보여 준다("스캔 뒤 설치됨: <이름>"). 고를 때 이미 "설치됨"이었던 행(설치된 앱의 큰 캐시를 알고 고른 경우)은 이 이유로 거부하지 않는다(감사 P-6). "설치 폴더"(또는 그것을 품은 상위)가 됐다면 고를 때 상태와 관계없이 거부한다.
- 고를 때 "설치 흔적 없음"이었던 항목인데 다시 모으기에서 핵심 소스가 실패하면 거부한다("설치 목록을 다시 확인하지 못함"). 사용자가 그 표시를 보고 골랐을 수 있기 때문이다. 다른 표시였던 항목은 재검사 실패로 거부하지 않는다. 이 기능이 없을 때와 같다.
- 다시 보는 주석: 고른 행 자신의 것, 그 안의 행들의 것, 그리고 "모름" 행이면 그 행이 든 주석 단위의 것(M4b 감사 P-2). 주석이 있거나 회사 폴더인 "모름" 행은 그 경로 자체도 새 설치 위치와 비교한다("스캔 뒤 설치된 앱의 설치 폴더로 확인됨", M4b 감사 P-1).
- `action_log`: 거부는 "앱 확인: <이유>", 통과해 옮긴 항목은 "#<id>, 앱 데이터 재검사 통과(설치 흔적 없음)"처럼 고를 때 상태를 남긴다. 앱 이름은 남기지 않는다(M4b 감사 P-7).

## 아키텍처

```
scan 시작 ─┬─ walk(후보 자리 노드 유지, 후보마다 실행 파일·세이브 수·최근 변경) ─┐
           └─ apps::inventory::collect(AppEnv) ─────────────────────────────────┴─ tidy → judge → apps::link::annotate → ScanResult
M4 격리 ─ apps::inventory::collect ─ apps::link::recheck(고를 때 상태, 지금 인벤토리) ─ 허용/거부
```

- `core/apps/mod.rs`: `AppInventory { entries: Vec<AppEntry>, sources: Vec<SourceStatus>, dropped_paths: u32 }`, `AppEntry { source: AppSource, name, publisher, install_dirs: Vec<CanonPath>, exe_names, tokens }`, `SourceStatus { source, state: Ok | Absent | Failed(String) | Partial(String) }`.
- `core/apps/env.rs`: `AppEnv` 트레이트(레지스트리 읽기, 파일 읽기, 폴더 목록, 프로세스 목록, 바로 가기 풀기, 알려진 폴더). 실제 구현 `Win32AppEnv`와 테스트용 `FakeAppEnv`. `FileOpener`·`ProtectContext::for_test`와 같은 방식이다. **테스트는 실제 레지스트리에 쓰지 않는다.**
- `core/apps/sources/*.rs`: 소스마다 `fn collect(env: &dyn AppEnv) -> (SourceStatus, Vec<AppEntry>)`. 한 소스의 패닉이나 오류가 다른 소스를 멈추지 않는다(소스마다 `catch_unwind` 대신 `Result`로 끝내고, 패닉은 릴리스 `panic = "abort"`라 막을 수 없으므로 파서가 패닉하지 않게 테스트한다).
- `core/apps/vdf.rs`: Valve KeyValues(텍스트) 파서. 따옴표 이스케이프, 주석, 중첩, 깨진 파일(→ `Partial`), 아주 큰 파일(상한 16 MB). 퍼즈 비슷한 무작위 입력 테스트로 패닉이 없음을 확인한다.
- `core/apps/names.rs`: 정규화와 맞추기(순수 함수, 표 테스트).
- `core/apps/link.rs`: `annotate(node, facts, inventory, cfg) -> Option<AppLink>`, `recheck(...)`. `AppLink { state: Installed{name, via} | InstallDir{name} | NoTrace{sources_checked, idle_days, unsupported_launchers, save_files} | Unknown{why} }`.
- `rules/apps.json`(내장 데이터, `rules.json`처럼 버전·라이선스 표기, M5부터 SQLite로 갱신): `vendor_containers`, `skip`, `generic`, `aliases`, `unsupported_launchers`(감지 경로), `save_patterns`. 읽기에 실패하면 기능 전체를 끈다(표시 없음, 지금과 같음). 규칙 파일 실패 처리(감사 C-2)와 같은 쪽이다.
- **스캔 연결**: `ScanConfig.apps: Option<AppsConfig>`(`min_bytes`, `idle_days`, 기준 폴더). walk는 후보 자리(위치로만 정함)의 폴더를 `min_bytes` 이상이면 노드로 남기고, 후보마다 실행 파일 수·세이브 수를 센다(`NodeFacts`에 필드 추가). 인벤토리는 `walk_phase`가 시작할 때 다른 스레드에서 모으고, tidy 전에 `join`한다(시간 상한 안에서). `judge`는 바꾸지 않는다. 판정 뒤 `link::annotate`가 `FlatNode.app_link`를 채우고, 설치 폴더면 `blocked = Some(Blocked::InstalledApp)`와 `action = uninstall_app`을 넣는다(칸 계산 전에).
- `ScanSummary.apps: Option<AppsSummary { sources, unsupported_launchers, dropped_paths, no_trace_count, no_trace_bytes }>`. 스캔 기록(`append_scan_log`)에는 소스 상태와 개수만 남기고 앱 이름은 남기지 않는다.
- **선택(T11)과의 관계**: `selection::start`의 선택 불가 이유에 `InstalledApp`(그 행)과 `ContainsInstalledApp`(그 상위)이 더해진다(tidy가 정하므로 선택 코드는 그대로). 자동 체크 대상은 내장 규칙 "안전"뿐이라 자동으로 빠진다. 잔여 모음 구역에는 묶음 체크가 없다. Rust의 묶음은 규칙 묶음뿐이고 주석 대상(규칙 없음)은 거기 들 수 없으므로 커맨드로 우회할 길이 없다(eng 리뷰 A3, L5 테스트로 확인).
- **동시성**: 인벤토리 스레드는 COM(`CoInitializeEx`, 바로 가기·WinRT)을 자기 스레드에서만 초기화한다. walk 풀(rayon)에서는 COM을 쓰지 않는다. 새 스캔이 시작되면 이전 인벤토리 결과는 세대로 버린다(D4와 같음). 취소 토큰을 인벤토리에도 넘긴다.

## 조심할 점 (전부)

1. **"없다"는 증명이 아니다.** 포터블 앱, 지원하지 않는 런처, 다른 사용자 계정으로 설치한 앱, 연결되지 않은 외장 드라이브의 라이브러리는 목록에 없다. 그래서 문구는 언제나 "확인한 목록에 없음"이고, 핵심 소스가 하나라도 실패하면 표시를 멈춘다.
2. **세이브는 다시 만들 수 없다.** 등급을 절대 올리지 않고, 세이브로 보이면 강한 경고를 띄우며, 묶음 체크를 막는다.
3. **설치 폴더를 데이터로 착각하지 않는다.** Squirrel(Discord·Slack), itch, 일부 런처는 `%LOCALAPPDATA%\<앱>`에 앱 자체를 설치한다. 설치 위치 일치나 실행 파일이 있으면 "설치 흔적 없음"이 될 수 없고, 설치 위치가 맞으면 선택 불가다.
4. **엉터리 레지스트리 값.** `InstallLocation`이 `C:\`, 사용자 폴더, `%LOCALAPPDATA%`인 항목, `msiexec.exe`·`Installer\{GUID}`를 가리키는 값, 공유 회사 폴더는 버린다(R2-15). 버리지 않으면 모든 것이 "설치 폴더"로 막히거나 엉뚱한 앱과 이어진다.
5. **32/64비트 레지스트리 뷰.** 두 뷰를 명시적으로 모두 읽는다. 한쪽만 읽으면 32비트 게임 대부분이 "설치 흔적 없음"으로 잘못 나온다.
6. **HKCU와 HKLM.** 사용자별 설치(HKCU)를 빼먹으면 그 앱들의 데이터가 잘못 표시된다. 다른 사용자의 HKCU는 읽지 않는다. 그 사람의 AppData도 대상이 아니므로 어긋나지 않는다.
7. **이름 맞추기는 잘못된 "설치됨" 쪽으로 기운다.** 짧은 이름 포함, 회사 이름, 별칭을 넉넉하게 맞춘다. 반대로 GUID·일반 이름은 판단하지 않는다.
8. **한글·현지화 이름.** MUI 문자열을 풀고, 별칭 목록을 두고, 최근 변경·실행 파일 확인으로 한 번 더 거른다.
9. **최근 변경 시각.** 시계가 틀렸거나 미래 시각인 파일, 읽지 못한 시각은 "최근에 바뀜"으로 본다(막는 쪽).
10. **Steam 라이브러리가 외장 드라이브에 있을 때.** `libraryfolders.vdf`의 라이브러리 중 하나라도 없거나 못 읽으면 Steam 소스는 `Partial`이고 표시를 멈춘다.
11. **파서가 앱을 죽이지 않게.** 릴리스는 `panic = "abort"`라 VDF·JSON 파서의 패닉 하나가 앱 전체를 끈다. 입력 크기 상한, 깊이 상한, 무작위 입력 테스트를 둔다.
12. **시간 상한.** 네트워크 드라이브에 있는 바로 가기 대상이나 느린 WinRT 호출이 스캔을 붙잡지 않게 한다. 시간이 다 되면 소스를 실패로 두고 표시를 멈춘다.
13. **스캔과 격리 사이의 재설치.** 격리 직전에 다시 모으고, "설치 흔적 없음"으로 골랐던 항목은 재확인에 실패하면 거부한다.
14. **경로 다루기는 기존 규칙 그대로.** `\\?\` 읽기, `CanonPath`(NTFS 대소문자 규칙) 비교, 8.3 펼침, 끝 점·공백 처리. 이름 맞추기용 정규화를 경로 비교에 절대 쓰지 않는다.
15. **보호가 이긴다.** 보호 사유, 동기화 루트, 리파스 포인트, 규칙 판정이 있는 폴더에는 표시를 달지 않는다. 이 기능은 S1~S12 어느 것도 약하게 만들지 않는다.
16. **개인정보.** 설치된 앱 목록은 기기 밖으로 나가지 않는다. 스캔 기록에 앱 이름을 남기지 않고, M5 AI에는 상태만 보낸다. 예외 하나(L8 뒤 소유자 요청): "판단 못함"·"설치 흔적 없음" 행의 [구글에서 검색]을 사용자가 누르면 그 폴더의 이름만 담긴 구글 검색 주소가 기본 브라우저로 열린다. 화면은 행 번호만 보내고 이름과 주소는 Rust가 만든다(`search_folder_name`, `core/apps/search.rs`). 경로와 설치 목록은 보내지 않는다.
17. **자기 자신.** ClearCache의 데이터 폴더와 격리함은 후보에서 뺀다.
18. **Unity·Unreal 엔진 자체.** `LocalLow\Unity`, `%LOCALAPPDATA%\UnrealEngine`처럼 엔진·편집기가 만드는 폴더는 게임 데이터가 아니다. `generic`/`skip`에 둔다.
19. **런처 캐시.** Steam·Epic의 자체 캐시(`%LOCALAPPDATA%\Steam\htmlcache`, `EpicGamesLauncher\Saved\webcache`)는 이 기능이 아니라 규칙 DB가 다룰 일이다. 이 기능은 앱 단위 폴더만 본다.
20. **같은 폴더에 표시가 둘 생기지 않게.** 회사 폴더는 요약만, 자식은 개별 표시다. 부모·자식 동시 선택은 지금처럼 배제된다(T11).

## 작업 목록

크기는 human / CC 기준 추정이다. 각 작업은 앞 작업에 의존한다(L3·L4는 나란히 가능).

- [x] **L0 (P1, ~2시간 / ~15분)** — eng 리뷰. 이 문서의 결정(핵심/보조 소스, 추가 확인 세 가지, 묶음 체크 금지, 재검사)을 확정하고 미결(아래)을 정한다.
- [x] **L1 (P1, ~1일 / ~40분)** — `apps.json`(스키마, 버전, 라이선스), `AppEnv` 트레이트와 `FakeAppEnv`, `AppInventory` 타입, 소스 상태 모델. 테스트: 파일 읽기 실패 시 기능 꺼짐.
- [x] **L2 (P1, ~2일 / ~1시간)** — 핵심 소스: Uninstall(두 뷰·HKCU·MUI·경로 해석·R2-15 거르기), `Programs\*`, Steam(VDF 파서, 라이브러리, 외장 드라이브 `Partial`), Epic, GOG, Ubisoft. 테스트: 소스마다 정상·없음·깨짐·일부 실패, 엉터리 `InstallLocation` 표, VDF 무작위 입력에서 패닉 없음.
- [x] **L3 (P2, ~1일 / ~40분)** — 보조 소스: 스토어 앱(레지스트리, C1), 시작 메뉴 바로 가기(개수·시간 상한), scoop·winget·choco, 실행 중 프로세스, 지원하지 않는 런처 감지. 테스트: 시간 초과 시 실패 상태.
- [x] **L4 (P1, ~1일 / ~40분)** — `names.rs` 정규화·맞추기와 `link.rs` 판정. 테스트: 판정 표(경로 일치 → 설치 폴더와 상위 전파, 이름 단계마다 설치됨, 회사만 맞음, GUID·일반 이름 → 판단 못함, 최근 변경·실행 파일·핵심 소스 실패마다 "설치 흔적 없음"이 안 됨). 일부러 끄는 검사: 추가 확인 셋을 하나씩 빼면 각각 실패하는지.
- [x] **L5 (P1, ~1일 / ~40분)** — 스캔 연결: 후보 자리 노드 유지(`min_bytes`), 후보마다 실행 파일·세이브 수, 인벤토리 스레드와 마감까지 기다리기, `annotate`, `Blocked::InstalledApp`·`ContainsInstalledApp`(상위 전파), `ScanSummary.apps`, 스캔 기록. 테스트(TestZone 픽스처 + `FakeAppEnv`): 가짜 LocalAppData·LocalLow 구조에서 표시 네 가지가 모두 나옴, 회사 폴더 요약, 보호·규칙 폴더에는 표시 없음, 기준 폴더 해석 실패 시 표시 없음, 노드 수·메모리 측정(검증 4-1 방식). 실측(개발 PC `AppData`, 읽기만): 노드 117 → 208, 스캔 3.4초, 설치 폴더 9·설치됨 38·판단 못함 20·설치 흔적 없음 0.
- [x] **L6 (P1, ~1일 / ~40분)** — 화면: 근거 줄, 모음 구역(묶음 체크 금지, 나눠 보여 주기), 주석 행은 "다시 묻지 않기"와 관계없이 늘 모달, 요약 줄 소스 상태, 툴팁, 경고 모달 문구·세이브 강한 경고, 설치 폴더 칸. Vitest. (늦은 이벤트·Rust 묶음 거부는 없앰: eng 리뷰 A1·A3) 구현 메모: "앱 제거 화면 열기"는 새 커맨드를 늘리지 않으려고 버튼 대신 "설정 > 앱 > 설치된 앱에서 제거하세요" 문구로 안내했다. "설치됨" 행도 주석이 붙은 행이라 늘 모달을 띄운다.
- [x] **L7 (P1, ~1일 / ~40분)** — M4 재검사 연결: 격리 요청마다 인벤토리 다시 모으기, `recheck`, 거부 이유, `action_log`. 테스트: 스캔 뒤 설치됨 → 거부, 재확인 실패 → "설치 흔적 없음"이었던 것만 거부.
- [ ] **L8 (P1, ~2시간 / ~15분)** — 검증: 소유자 PC와 노트북에서 "설치 흔적 없음" 목록을 뽑아 **소유자가 하나씩 확인**한다. 합격 기준: 소유자가 지금 쓰는 앱의 폴더가 "설치 흔적 없음"으로 나온 경우 0건. 한 건이라도 있으면 원인(소스 누락, 이름 맞추기)을 고치고 다시 잰다. 인벤토리 시간, 후보 수, 메모리를 기록한다. 따로 볼 것(M4b 감사 P-3): 설치된 Unreal 게임의 데이터 폴더(`%LOCALAPPDATA%\<프로젝트>\Saved`)가 "설치됨"으로 나오는지, Steam이 만드는 Uninstall 키(`Steam App <id>`)가 무엇을 주는지. 그 뒤 SPEC에 반영한다(판정 모델, 화면, S3 재검사, 개발 단계 표).

## 감사 반영 (2026-12-28)

M3b 감사([docs/audits/2026-12-28-m3b.md](../audits/2026-12-28-m3b.md) 8절)의 설계 지적을 본문에 넣었다.

| 지적 | 반영한 곳 |
| --- | --- |
| P-1(중간) 설치 폴더 차단이 상위로 안 올라감 | "판정 순서": `InstalledApp`을 보호 사유처럼 상위로 전파. L4·L5 테스트: 회사 폴더 아래 설치 폴더가 있으면 회사 폴더 `targets` 거부 |
| P-2(중간) "다시 묻지 않기"가 이 행들의 모달을 끔 | "화면": 주석이 붙은 행은 늘 모달, 그 모달에는 "다시 묻지 않기" 없음. L6 테스트 |
| P-3(낮음) M5 AI 판정 뒤 주석이 빠지고 등급이 오를 수 있음 | 대상에 출처 `ai` 포함, M5 요구사항(후보 자리는 AI도 "모름"보다 올리지 않음) |
| P-4(낮음) 회사 폴더 판정과 walk의 데이터 흐름이 안 맞음 | "크기 기준과 노드 유지": walk는 두 단계를 남기고 tidy가 단위를 고름 |
| P-5(낮음) "아무것도 새로 고를 수 없음" 원칙과 새 행이 충돌 | 원칙 문장을 "지금보다 위험하게 만들지 않음"으로, 모음 행·요약 띠 변화를 L5 테스트에 |
| P-6(낮음) 재검사의 "설치됨" 뜻이 모호, 인벤토리가 결과를 늦춤 | "격리 직전 재검사": 상태 변화만 거부. "설치 목록": 마감(스캔 시작 + 5초)까지만 기다림(eng 리뷰 A1에서 1초 + 늦은 이벤트를 바꿈) |

## 미결 (L0에서 정함 → 아래 "Eng 리뷰"의 표)

- U-L1: `idle_days` 기본값(90일 제안)과 `min_bytes`(100 MiB 제안). 설정 화면(M6)에서 바꿀 수 있게 할지.
- U-L2: Roaming(`%APPDATA%`)을 처음부터 넣을지. Electron 앱 데이터가 많아 표시가 많아지지만, 설치된 앱과 잘 맞는다.
- U-L3: Battle.net(`product.db`, protobuf)·EA app·Riot을 지원할지, 감지만 할지(지금 제안은 감지만).
- U-L4: BAM(`HKLM\SYSTEM\CurrentControlSet\Services\bam\State\UserSettings\<SID>`)을 관리자 없이 읽을 수 있으면, 마지막 실행 근거로 쓸지(Q1의 남은 조사).
- U-L5: `Documents\My Games`, `Saved Games`(`FOLDERID_SavedGames`)는 개인 폴더·세이브라 후보에서 빼는 것을 제안. 보여 주기만 할지.

## Eng 리뷰 (2026-12-30)

대상: 이 문서(`docs/plans/leftover-app-data.md`). 리뷰어: `/plan-eng-review`(Claude), 위임 진행(사용자 2026-12-30 "정말 결정이 필요한 거 빼고 spec 계획대로"): 결정은 추천안으로 정하고 여기 남긴다. 외부 의견(Outside Voice)은 사용자가 건너뛰기로 정함(구현 뒤 감사 세션이 독립 검토).

### 범위 기록 (Scope Challenge)

- 결과: scope accepted as-is(기능 빼기 없음). 단, 아래 A1·A3으로 **구현 장치 둘을 줄인다**(늦은 `AppLinks` 이벤트, Rust 묶음 거부). 동작 약속은 그대로이거나 더 막는 쪽이다.
- 복잡도: 새 Rust 파일 약 10개(`core/apps/{mod,env,vdf,names,link}.rs`, `sources/{uninstall,programs,steam,epic,gog,ubisoft,store,shortcuts,pkgmgr,process,launchers}.rs` 중 작은 것은 합침), 새 데이터 파일 1개(`rules/apps.json`), 고치는 기존 파일 약 10개(`paths.rs`, `scan/walk.rs`, `scan/tree.rs`, `scan/mod.rs`, `quarantine/mod.rs`, `commands.rs`, `types.ts`, `FolderTree`·경고 모달·요약 줄 화면 파일). [estimated]
- 이미 있는 것:
  - 레지스트리 읽기(`RegOpenKeyExW`·`RegEnumKeyExW`·`RegGetValueW`): `src-tauri/src/core/scan/syncroots.rs:434-600`.
  - 프로세스 목록(Toolhelp32): `src-tauri/src/core/quarantine/mod.rs:1036-1060`.
  - 알려진 폴더와 디버그 가짜 홈: `paths::known_folder`·`debug_folder`(`paths.rs:153-210`). LocalLow는 없음 → 추가.
  - 판정 출처: `VerdictSource::None`(`rules/mod.rs:53`). `ai`는 M5에서 생긴다.
  - 노드 유지 필터: `walk.rs:592-594`(`pinned || >= threshold || rule || keeps_rule_node`), tidy 유지 규칙: `tree.rs:290-335`.
  - 선택 불가 이유와 `targets` 거부: `tree.rs:46-83`, `tree.rs:746-783`. 묶음은 규칙 묶음뿐: `tree.rs:276-287`(`by_rule`), `selection.rs:872`(`toggle_group`).
  - 경로 해석: `paths::resolve`, `CanonPath`.
  - `windows` 크레이트 기능에 `Win32_System_Registry`·`Win32_System_Com`·`Win32_UI_Shell`·`Win32_System_Diagnostics_ToolHelp`가 이미 있다(`Cargo.toml:26`). WinRT 기능은 없다.
- 검색: 하지 않음(새 라이브러리 없음, Win32 API는 이미 쓰는 것들). [Layer 1]
- TODOS.md: 없음.

### 발견과 결정

**1. 아키텍처**

- **A1 [P1] (confidence 8/10) 늦은 `AppLinks` 이벤트를 없앤다.** "설치 목록"의 감사 P-6(나)는 walk 끝에서 1초만 기다리고, 늦으면 결과를 먼저 보낸 뒤 주석·차단을 새 이벤트로 보내 선택을 다시 막고 체크를 푼다. 새 이벤트, 선택 갱신, 체크 해제 알림, "확인 중" 화면 상태가 모두 새로 생기고, 그 사이 상위 행이 잠깐 선택 가능한 틈을 막는 장치가 또 필요하다. **결정**: 인벤토리는 스캔 시작과 함께 따로 돌고(상한 5초), walk가 끝나면 **인벤토리의 마감(스캔 시작 + 5초)까지만** 기다린다. walk가 5초보다 오래 걸리면(사용자 폴더 스캔은 보통 그렇다) 기다림이 없고, 짧은 스캔만 최대 5초 늦어진다. 마감을 넘기면 남은 소스는 `Failed(시간 초과)`이고 "설치 흔적 없음"과 "설치 폴더" 차단 없이 결과를 보인다(지금과 같은 상태, 더 위험하지 않음). 감사가 허용한 "기다리는 시간의 상한"을 5초로 정한 것이다. 이벤트·재차단 장치가 사라진다.
- **A2 [P2] (9/10) 인벤토리는 필요한 스캔에서만 모은다.** 스캔 루트가 기준 폴더(LocalAppData·LocalLow·Roaming) 중 하나를 품거나 그 안일 때만 모은다. `C:\Windows`나 D: 스캔에서는 모으지 않고 `ScanSummary.apps = None`이다.
- **A3 [P2] (9/10) `Refusal::GroupNotAllowed`는 만들지 않는다.** Rust의 묶음은 규칙 묶음뿐이다(`tree.rs` `by_rule`). 주석 대상은 판정 출처 `none`(규칙 없음)이라 어떤 규칙 묶음에도 들어갈 수 없다. 모음 구역은 행을 모아 보여 주는 화면일 뿐이고 묶음 체크 자체가 없으므로 커맨드로 우회할 길이 없다. 대신 L5 테스트가 "주석이 붙은 행은 `group_id`가 없다"를 확인한다.
- **A4 [P1] (8/10) 설치 폴더 차단과 전파는 tidy 1단계 직후에 한다.** 설치 폴더 행: 판정의 `action`을 `uninstall_app`으로 바꾸고(칸 (3)), `blocked = Blocked::InstalledApp { name }`. 그 위의 모든 조상 행: 이미 막혀 있지 않으면 `Blocked::ContainsInstalledApp`(칸은 그대로, D13의 `Contains`와 같음). 칸 합계·D24 선택 불가 몫은 그 뒤 5단계에서 계산하므로 따로 고칠 것이 없다. `targets`는 막힌 행을 이미 거부한다(테스트로 확인).
- **A5 [P2] (8/10) walk가 모을 것**: `TreeNode`·`NodeFacts`에 `app_slot: u8`(0 아님, 기준 폴더 아래 1단계 또는 2단계), `exe_files: u32`, `save_files: u32`, `save_example: Option<String>`(첫 하나, 후보 기준 상대 경로), `direct_dirs: u32`, `keeps_app_node: bool`. 노드 유지: `app_slot > 0 && logical >= min_bytes`이면 남기고, `keeps_app_node`로 기준 폴더까지 위가 남는다(`keeps_rule_node`와 같은 방식). 멈춤 규칙 폴더 아래에서도 수는 센다(크기와 같다). 읽지 못한 하위가 있으면(`skipped_descendants > 0`) "판단 못함: 일부를 읽지 못함".
- **A6 [P2] (9/10) 기준 폴더**: `KnownFolder::LocalAppDataLow`(`FOLDERID_LocalAppDataLow`)를 더하고, 디버그 가짜 홈에는 `AppData\LocalLow`로 둔다.

**2. 코드 품질**

- **C1 [P2] (8/10) 스토어 앱은 WinRT 대신 레지스트리로 읽는다.** `PackageManager`는 `windows` 크레이트에 WinRT 기능(`Management_Deployment`, `Foundation_Collections`)과 COM 아파트 초기화를 더한다. 보조 소스이고 이름만 쓰므로 `HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages\<패키지 전체 이름>`의 키 이름(이름 부분)과 `DisplayName`(`@{…}`·`ms-resource:`이면 버림)으로 충분하다. 실패해도 보조라 "설치됨" 근거만 준다.
- **C2 [P2] (8/10) 바로 가기는 `IShellLinkW::GetPath(SLGP_RAWPATH)`만 쓰고 `Resolve`는 부르지 않는다.** `Resolve`는 대상을 찾으려 네트워크·디스크를 뒤질 수 있다. COM은 인벤토리 스레드에서만 `CoInitializeEx(COINIT_APARTMENTTHREADED)`.
- **C3 [P2] (9/10) 레지스트리 읽기는 `syncroots.rs`의 방식을 따르되 `AppEnv` 뒤로 숨긴다.** 실제 구현은 `Win32AppEnv` 하나에 모으고, 소스 모듈은 `&dyn AppEnv`만 본다. 테스트는 `FakeAppEnv`만 쓴다(실제 레지스트리·파일 읽기 없음).

**3. 테스트** (아래 그림과 표)

- **T1 [P1] 일부러 끄는 검사(mutation)**: 추가 확인 셋(오래됨·실행 파일·링크/보호)과 "핵심 소스 실패 시 멈춤", 상위 전파, 재검사 거부를 하나씩 끄면 각각 테스트가 실패하는지 확인한다(M4와 같은 방식).
- **T2 [P1] 파서 패닉 없음**: VDF·Epic JSON에 무작위·잘린·깊은 입력(시드 고정 의사 난수 수천 개)을 넣어 패닉이 없음을 확인한다. 깊이 상한 64, 크기 상한 16 MB.

**4. 성능**

- **P1 [P2] (7/10)** 인벤토리: Uninstall 키 수백 개 열거는 100 ms 안팎, 바로 가기 최대 2,000개·1초, 프로세스 목록 수십 ms [estimated]. walk와 나란히 돌아 대부분 가려진다. L8에서 소유자 PC의 실제 시간을 잰다.
- **P2 [P3] (8/10)** 노드: 기준 폴더 셋 × 두 단계 × 100 MiB 이상이라 수십 개 늘어난다. `TreeNode`에 필드 6개(약 40바이트)가 늘지만 walk 중 임시 노드라 문제없다. L5에서 노드 수를 잰다.

### 미결 결정 (U-L1~U-L5)

| 미결 | 결정 | 이유 |
| --- | --- | --- |
| U-L1 | `idle_days` 90, `min_bytes` 100 MiB. `AppsConfig` 상수로 두고 설정 화면은 M6에서 | 계획의 제안값. 설정 화면은 M6 범위 |
| U-L2 | Roaming을 처음부터 넣는다 | Electron 앱 데이터는 설치 목록과 잘 맞아 "설치됨"이 대부분이다. 빼면 그 폴더들이 근거 없는 "모름"으로 남는다 |
| U-L3 | Battle.net·EA·Riot은 감지만 | `product.db`(protobuf) 파서는 새 위험을 더한다. 감지만으로 문구가 "확인 못 한 런처"로 바뀌어 사용자에게 알린다 |
| U-L4 | BAM은 쓰지 않는다 | `HKLM\SYSTEM\…\bam`은 보통 관리자·SYSTEM만 읽고, 마지막 실행 근거는 "설치됨" 쪽 보조일 뿐이다 |
| U-L5 | `My Games`·`Saved Games`는 후보가 아니다 | 기준 폴더(AppData) 밖이라 후보 규칙에 이미 들지 않는다. 따로 할 일 없음 |

### 실패 경로 (Failure modes)

| 경로 | 무엇이 잘못되나 | 막는 것 | 테스트 | 사용자에게 보임 |
| --- | --- | --- | --- | --- |
| Uninstall 한 뷰만 읽음 | 32비트 게임 데이터가 "설치 흔적 없음" | 두 뷰를 명시해 읽음 | L2 표 | — |
| Steam 외장 라이브러리 빠짐 | 그 게임 데이터가 "설치 흔적 없음" | Steam `Partial` → 표시 멈춤 | L2 | 요약 줄 |
| `InstallLocation = C:\` | 모든 행이 "설치 폴더"로 막힘 | R2-15 거르기 | L2 표 | 요약 줄 "버린 경로 N" |
| 한글 `DisplayName` | 쓰는 앱이 "설치 흔적 없음" | 별칭, 최근 변경, 실행 파일 | L4 | — |
| 파서 패닉 | 릴리스 앱 종료(`panic = "abort"`) | 상한·무작위 입력 | L2 | — |
| 인벤토리 지연 | 결과가 늦음 | 5초 마감 → 실패로 둠 | L3·L5 | 요약 줄 "시간 초과" |
| 스캔 뒤 재설치 | 다시 깐 게임 데이터 격리 | L7 재검사 | L7 | 거부 이유 |
| 재검사 중 소스 실패 | "설치 흔적 없음"을 믿고 고른 것이 확인 없이 옮겨짐 | 그 항목만 거부 | L7 | 거부 이유 |
| 회사 폴더 아래 설치 폴더 | 회사 폴더째 격리 | `ContainsInstalledApp` 전파 | L5 `targets` | 선택 불가 이유 |
| "다시 묻지 않기" | 세이브 안내 없이 체크 | 주석 행은 늘 모달 | L6 Vitest | 모달 |

critical gaps: 0(모든 경로에 막는 것과 테스트가 있다).

### 테스트 그림

```
inventory::collect(env, deadline)
 ├─ uninstall: HKLM64 / HKLM32 / HKCU64 / HKCU32 ─ ok · absent · 키 하나 깨짐(Partial) · 열기 실패(Failed)
 │    └─ 경로: REG_EXPAND_SZ · 따옴표+인자 · msiexec · Installer\{GUID} · 루트 · 기준 폴더 · 공유 회사 폴더 → 버림
 ├─ programs: 있음 · 없음 · 읽기 실패
 ├─ steam: 없음(Absent) · vdf 정상 · 라이브러리 하나 없음(Partial) · vdf 깨짐(Partial) · 무작위 입력(패닉 없음)
 ├─ epic / gog / ubisoft: 없음 · 정상 · 깨진 항목
 ├─ 보조: store · 바로 가기(상한) · scoop/winget/choco · 프로세스 · 런처 감지
 └─ 마감 넘김 → 남은 소스 Failed(시간 초과)
link::annotate(candidate, facts, inventory)
 ├─ 대상 아님: 출처 rule/safety · 보호 · 동기화 · 리파스 → None
 ├─ 경로 일치 → InstallDir(+ 조상 ContainsInstalledApp, targets 거부)
 ├─ 실행 중 exe → Installed(실행 중)
 ├─ 이름: 같음 · 포함(4자↑) · 단어 겹침 0.5↑ · 별칭 → Installed
 ├─ 회사만 맞음 → Unknown(같은 회사의 다른 앱)
 ├─ GUID·3자 미만·generic → Unknown
 └─ 어느 것도 아님: 핵심 실패 → Unknown · 최근 변경/미래 시각 → Unknown · 실행 파일 → Unknown · 일부 못 읽음 → Unknown · 모두 통과 → NoTrace(+런처 문구, 세이브 수)
scan (TestZone 픽스처 + FakeAppEnv)
 ├─ 표시 네 가지, 회사 폴더 요약, 노드 유지(min_bytes), 두 단계 중 단위 고르기
 ├─ 합계 그대로 · 칸 이동 · 주석 행 group_id 없음 · 기준 폴더 실패 시 표시 없음
 └─ 스캔 기록에 앱 이름 없음
quarantine recheck
 ├─ NoTrace/Unknown → 지금 Installed/InstallDir → 거부
 ├─ Installed였던 행 → 그대로 허용 · InstallDir이 됨 → 거부
 └─ 재수집 핵심 실패 → NoTrace였던 것만 거부
screen (Vitest)
 └─ 근거 줄 · 모음 구역(묶음 체크 없음) · 주석 행 늘 모달(다시 묻지 않기 없음) · 세이브 강한 경고 · 요약 줄
```

### 범위 밖 (NOT in scope)

- 기준 폴더 밖의 설치 위치 차단(예: `D:\SteamLibrary\steamapps\common\X`를 고르면 막기): 더 막는 방향이라 유용하지만 이 기능의 범위(AppData 잔여 데이터) 밖이다. 후보만 본다. 나중 후보.
- Battle.net·EA·Riot 목록 읽기(U-L3), BAM(U-L4), 설정 화면(U-L1, M6), 레지스트리 정리·앱 제거 실행.

### 병렬화

없음. L1→L2→(L3, L4)→L5→L6→L7 순서이고 같은 모듈(`core/apps`, `scan`)을 고쳐 나눌 이득이 적다. 한 세션에서 순서대로 한다.

## 구현 기록 (2026-12-30, L1~L7)

| 작업 | 커밋 | 확인 |
| --- | --- | --- |
| L1 데이터·`AppEnv`·타입 | `efef0cf` | 내장 `apps.json` 읽기, 깨진 파일이면 기능 꺼짐 |
| L2 핵심 소스·경로 거르기 | `d8789f7` | 소스마다 정상·없음·깨짐·일부, VDF 무작위 입력 5000개 패닉 없음 |
| L3 보조 소스·런처 감지 | `2a5a217` | 시간 초과 시 `Failed(시간 초과)`. 개발 PC 실측 0.76초(항목 1059, 설치 위치 330) |
| L4 이름 맞추기·판정 | `6822bea` | 판정 표, 변이 8개 모두 잡힘 |
| L5 스캔 연결 | `d0d818a` | 픽스처에서 네 가지 표시·회사 폴더 요약·보호/규칙 폴더 제외·기준 폴더 실패·시간 초과·스캔 기록에 이름 없음. 변이 2개(판정 출처 필터, 상위 전파) 잡힘. 개발 PC `AppData` 실측: 노드 117 → 208, 3.4초 |
| L6 화면 | `d4cec27` | Vitest: 모음 구역 묶음 체크 없음(aria-disabled), 200개씩, 주석 행 모달에 "다시 묻지 않기" 없음, 세이브 강한 경고 |
| L7 격리 직전 재검사 | `bd820a5` | 스캔 뒤 설치(이름·설치 위치) 거부, 다시 못 읽으면 "설치 흔적 없음"만 거부, 회사 폴더는 안의 주석마다 검사, 주석 없는 요청은 인벤토리를 읽지 않음. 변이 2개 잡힘 |

구현하며 정한 것(위임 범위의 일상 결정):
- 후보 단위는 `min_bytes` 이상만이다. 회사 폴더는 단위가 하나 이상일 때만 요약을 달고 남는다.
- 설치 폴더 안의 행 중 규칙·안전 규칙이 판정하지 않은 행도 `InstalledApp`으로 막는다(설치 폴더의 일부). 규칙 행(예: 캐시)은 그대로 둔다.
- 스캔 루트가 기준 폴더 두 단계 아래(회사 폴더 안)이면 회사 폴더가 트리에 없어 표시하지 않는다(표시 없음 = 지금과 같음).
- 새 필드(`app_link`, `app_vendor`, `ScanSummary.apps`)는 값이 없으면 직렬화하지 않는다. M2 골든 출력이 그대로다.
- "앱 제거 화면 열기" 버튼 대신 문구로 안내한다(새 커맨드 없음).
- 재검사는 `Skip::AppCheck`로 거부하고 다른 거부처럼 `action_log`에 남는다.

## M4b 감사 반영 (2026-12-30)

감사 `docs/audits/2026-12-30-m4b.md`(높음 0, 중간 3, 낮음 4). 모두 고쳤다. 회귀 테스트는 `quarantine_tests.rs`의 `m4b_audit`(8개), `inventory.rs`의 `m4b_audit`(3개), Vitest 5개다. 고친 줄을 하나씩 되돌리는 변이 7개가 모두 테스트에 걸렸다.

| 지적 | 고친 것 |
| --- | --- |
| P-1(중간) 단위가 아닌 설치 폴더가 위를 막지 않음 | `annotate_apps`가 인벤토리의 모든 설치 위치를 모든 행과 비교한다. 같은 행은 `InstalledApp`(판정 출처와 관계없이), 품은 행은 `ContainsInstalledApp`. 격리 직전에는 주석이 있거나 회사 폴더인 "모름" 행의 경로도 새 설치 위치와 비교한다(`link::install_dir_at`) |
| P-2(중간) 회사 폴더 행이 경고 장치를 비켜 감 | `VendorSummary`에 `installed`·`save_files`. 화면: 회사 폴더 행과 단위 안의 "모름" 행도 늘 모달(`alwaysAsks`), 세이브면 강한 경고(`warningFor`), 모달이 함께 옮겨질 것과 위 단위의 주석을 보여 줌. 격리 직전에는 위 단위의 주석도 다시 봄 |
| P-3(중간) Steam이 설치 폴더 안을 안 읽음 | `sources::add_install_names`: 게임 런처 네 소스가 설치 폴더 맨 위의 exe 이름과 `Binaries`를 가진 폴더 이름(최대 16개, `Engine` 제외)을 더한다. 읽기 실패는 `Partial`. L8 확인 항목에 더함 |
| P-4(낮음) 설치 폴더 안의 행이 "모름" 칸 | 안의 "모름" 행에 `UninstallApp` 칸을 줘 설치 폴더 행으로 접힘 |
| P-5(낮음) 마감 뒤 런처 감지 건너뜀 | 늘 감지 |
| P-6(낮음) 격리 쪽 재수집에 상한 없음 | `inventory::spawn`/`Pending::wait`를 스캔과 격리가 같이 쓴다(전용 스레드, 마감까지만 기다림). 참고 7(COM 아파트)도 함께 없어짐 |
| P-7(낮음) 계획 문구와 코드 | 위 문구를 코드에 맞췄고, 옮긴 항목의 기록에 고를 때 상태와 "재검사 통과"를 남긴다 |

참고 1~6, 8은 결함이 아니라 그대로 둔다(감사 문서의 "참고"). 참고 5(단위 아래 행의 세이브 신호·재검사)는 P-2와 함께 고쳤다.

## L8 중간 반영 (2026-12-31, 소유자 PC)

앱 이름은 이 문서에 적지 않는다(개인정보 16번). 실측은 `apps_live_inventory_counts`, `apps_live_scan_counts`(읽기 전용, 수만 찍음).

- **인벤토리:** 1.3초, 항목 955개(설치 위치 있는 것 275개, 버린 경로 23개). 핵심 목록 모두 읽음, 시작 메뉴는 시간 초과로 일부.
- **AppData 스캔:** 행 117 → 206(앱 주석 포함 3.4~4.5초). 설치됨 39, 설치 폴더 9, 판단 못함 19, 설치 흔적 없음 1.
- **설치 흔적 없음 1건:** `LocalLow` 아래 한 게임(810 MB, 305일 안 바뀜). Steam 라이브러리, 스토어 앱, Uninstall 키 어디에도 없음을 따로 확인했다(지운 게임). 지금 쓰는 앱 아님: 합격 기준 충족. 앞선 두 빌드의 화면은 "없음"을 보였지만, `6ce969a` 빌드의 사용자 폴더 스캔은 "설치 흔적 없는 앱 데이터 1개 (772.9 MB)"와 그 구역을 보였다(화면은 1024 단위라 810 MB와 같은 크기). 앞선 화면과 다른 까닭은 재현하지 못했다. **소유자 확인(2027-01-01): 더 하지 않는 게임이 맞다(소유자가 그 뒤 폴더를 지움). 이 PC는 합격.**
- **`Steam App <id>` 키:** `AppData\Local\Steam`이 Steam이 아니라 한 게임의 데이터로 나왔다. 키가 주는 것: `DisplayName`, `Publisher`, 빈 `InstallLocation`, `<Steam>\steam\games\<해시>.ico` 아이콘, `"<Steam>\steam.exe" steam://uninstall/<id>` 제거 명령. 64비트 보기에는 같은 이름의 빈 키도 있다. 세 가지를 고쳤다. (1) `Steam App <숫자>`·`Uplay Install <숫자>` 키 이름은 앱의 다른 이름(`tokens`)으로 쓰지 않는다(`launcher_key`; `steam`이 `steamapp` 안에 들어 있어 맞았다). (2) 그런 키에 `DisplayName`이 없으면 항목을 만들지 않는다(키 이름이 곧 앱 이름이 돼서 같은 일이 생겼다). (3) 제거 명령의 프로그램이 런처(`sources::is_launcher`: Steam, Ubisoft, EA, Origin, Epic, Battle.net, GOG Galaxy)이고 항목 자신이 그 런처가 아니면 그 exe 이름과 폴더를 버린다. 게임 자체는 Steam 소스(`appmanifest`)가 따로 찾는다. 테스트 `apps_uninstall_launcher_commands_stay_with_the_launcher`, 실측 테스트가 `Local\Steam`이 Steam으로 나오는지 본다. 처음엔 (3)만 고쳐 화면이 그대로였고, 다음엔 (1)까지 고쳤지만 빈 키가 남았다. 두 번 모두 실제 PC 확인으로 드러났다. 고친 뒤 화면에서 `Local\Steam` 행이 "설치됨: Steam(레지스트리)"로 나옴을 소유자가 확인했다.
- **Unreal 게임:** `%LOCALAPPDATA%\<프로젝트>` 폴더가 Steam 게임으로 "설치됨"(P-3이 동작함).
- **화면:** 후보가 0개일 때 설치 목록 줄에 "설치 흔적 없는 앱 데이터 없음"을 쓴다(핵심 목록을 다 읽었을 때만). "판단 못함"·"설치 흔적 없음" 행에 [구글에서 검색 ↗](위 16번의 예외).
- **메모리(사용자 폴더 스캔 뒤, debug 빌드):** 앱 프로세스 작업 메모리 64.9 MiB(최대 99.9 MiB, 전용 35.5 MiB). WebView2 프로세스 6개 합 373.4 MiB. 합계 약 449 MiB.
- **검색 링크:** 소유자가 눌러 기본 브라우저가 열림을 확인했다.
- **SPEC:** v1.15에 반영(새 절 "1-2. 잔여 앱 데이터", 판정 우선순위, 메인 화면, 아키텍처 경계, 격리함·S3 재검사, 데이터 구조).
- **남음:** 노트북. 결과가 다르면 SPEC도 고친다.

## GSTACK REVIEW REPORT

| Review | Trigger | Why | Runs | Status | Findings |
|--------|---------|-----|------|--------|----------|
| CEO Review | `/plan-ceo-review` | Scope & strategy | 0 | — | — |
| Outside Review | codex (not installed) → native fallback | Independent 2nd opinion | 0 | skipped | 사용자가 건너뜀(2026-12-30), 구현 뒤 감사 세션이 독립 검토 |
| Eng Review | `/plan-eng-review` | Architecture & tests (required) | 1 | ISSUES OPEN | 13 issues, 0 critical gaps (모두 계획에 반영, 위임 진행으로 추천안 채택) |
| Design Review | `/plan-design-review` | UI/UX gaps | 0 | — | — |
| DX Review | `/plan-devex-review` | Developer experience gaps | 0 | — | — |

- **OUTSIDE COVERAGE:** codex, plan-review, skipped(Codex 설치 안 됨, 사용자가 native fallback을 건너뛰기로 정함), findings 없음.
- **VERDICT:** 깨끗이 통과한 리뷰 없음. Eng Review는 발견 13건이 모두 계획에 반영되어 열린 결정은 없으나 기록상 issues_open — eng review required 표시는 구현 착수를 막지 않음(사용자 위임 2026-12-30).

NO UNRESOLVED DECISIONS
