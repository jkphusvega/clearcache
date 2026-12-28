# 잔여 앱 데이터 찾기 (M4b) — 구현 계획

> **상태: 계획만 있음(2026-12-28 작성). M4(격리함) 다음, M5(AI) 전에 한다.** 사용자 요청(2026-12-28): "AppData\Local이나 LocalLow에 게임을 설치했다가 지워도 데이터 폴더가 남는다. 그런 것도 구별해서 지울 수 있게." 이 문서는 구별에 필요한 것 전부(설치 목록 수집, 이름 맞추기, 판정, 화면, 격리 직전 재검사)와 조심할 점을 정한다. 시작하기 전에 eng 리뷰(`/plan-eng-review`)를 한 번 거친다.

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

**근본 원칙: 이 기능은 아무것도 새로 고를 수 있게 만들지 않는다.** 지금도 규칙에 없는 AppData 폴더는 "모름"으로 경고를 보고 고를 수 있다. 이 기능은 (가) 근거 한 줄을 더하고, (나) 작은 폴더도 보이게 하며, (다) 설치 폴더를 **더 막을** 뿐이다. 판정이 틀려도 지금보다 위험해지지 않게 하는 것이 설계의 기준이다. 다만 "설치 흔적 없음"이라는 말 자체가 사용자의 판단을 끌어당기므로, 그 표시는 아래 조건을 모두 만족할 때만 쓴다.

## 판정 순서와 기존 규칙과의 관계

SPEC "판정 우선순위"(안전 규칙 → 규칙 DB → AI → 모름)는 그대로 둔다. 이 기능은 우선순위의 새 단계가 아니다. 판정이 끝난 뒤 붙는 **주석**(`app_link`)이고, 등급·처리 방식·칸을 바꾸지 않는다. 예외는 "설치 폴더" 하나뿐이다. 이것은 더 막는 방향이라 우선순위와 부딪히지 않는다.

- **대상은 판정 출처가 `none`(규칙에 없는 "모름")인 폴더뿐이다.** 안전 규칙이나 규칙 DB가 판정한 폴더(npm-cache, Temp, `Packages`, 브라우저 프로필, pnpm 저장소 등)에는 주석을 달지 않는다. 규칙이 이미 더 정확하게 알고 있기 때문이다.
- 보호 사유가 하나라도 있는 폴더(S2 전파 포함)는 어떤 표시도 달지 않는다. 화면에는 지금처럼 보호 이유만 보인다.
- "설치 폴더" 차단은 새 차단 이유(`Blocked::InstalledApp`)다. 칸은 SPEC 1-1의 (3) "앱 제거"이고 [앱 제거 화면 열기](`ms-settings:appsfeatures`)를 안내한다. 이미 `%LOCALAPPDATA%\Programs\*`가 같은 칸이므로 화면 모델은 그대로다.
- M5 AI는 이 폴더들에 대해 `app_link` 결과를 **입력 사실로만** 받는다(상태와 확인한 소스 이름만 보내고, 설치된 앱 목록은 보내지 않는다). AI 판정은 "설치됨"이나 "설치 폴더"를 뒤집을 수 없다.

## 대상 폴더 (후보)

후보는 위치로만 정한다(이름으로 정하지 않음). 기준 폴더는 셸의 알려진 폴더로 얻는다(`paths::known_folder`, 환경 변수 아님).

| 기준 폴더 | 알려진 폴더 | 후보 단위 |
| --- | --- | --- |
| `%LOCALAPPDATA%` | `FOLDERID_LocalAppData` | 바로 아래 폴더. 그 폴더가 "회사 폴더"(아래)면 그 아래 폴더 |
| `AppData\LocalLow` | `FOLDERID_LocalAppDataLow`(새로 추가) | `<회사>\<제품>` 두 단계(Unity `persistentDataPath` 관례). 회사 폴더 자체도 요약으로 보여 줌 |
| `%APPDATA%`(Roaming) | `FOLDERID_RoamingAppData` | 바로 아래 폴더. 회사 폴더면 그 아래 |

- **회사 폴더**: 바로 아래에 폴더가 둘 이상 있고, 그 이름이 설치 목록의 `Publisher`와 맞거나, 기본 목록(`apps.json`의 `vendor_containers`)에 있는 폴더. 회사 폴더 자체에는 "설치 흔적 없음"을 달지 않는다. 자식마다 따로 판정하고, 회사 폴더에는 "N개 중 M개 설치 흔적 없음"이라는 요약만 보인다.
- **건너뛰는 폴더**(후보 아님, `apps.json`의 `skip`): OS·드라이버 회사(`Microsoft`, `Windows`, `Intel`, `NVIDIA`, `NVIDIA Corporation`, `AMD`, `Realtek` 등), Windows가 만드는 폴더(`Temp`, `Packages`, `Programs`, `ConnectedDevicesPlatform`, `D3DSCache`, `CrashDumps`, `VirtualStore`, `PlaceholderTileLogoFolder`, `Comms`, `Publishers` 등), 그리고 ClearCache 자신의 데이터 폴더.
- 기준 폴더 하나라도 얻지 못하면 그 기준 폴더 아래 후보는 만들지 않는다. 다른 기준 폴더는 그대로 진행한다. 안전 쪽이다: 표시가 없을 뿐 지금과 같다.
- **크기 기준과 노드 유지**: 지금 트리는 1 GiB 이상만 노드로 남긴다(D3). 잔여 데이터는 수백 MB가 흔하므로, 후보 자리의 폴더는 `min_bytes`(기본 100 MiB, 설정 가능) 이상이면 묶음 구성원처럼 노드로 남긴다. 후보 자리는 위치만 보고 정하므로 walk는 설치 목록을 몰라도 된다(아래 "아키텍처"). 후보 수는 보통 수백 개 이하라 메모리 걱정은 없다. 검증 4-1처럼 재서 기록한다.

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
| 스토어 앱 | `PackageManager.FindPackagesForUser("")`(WinRT) | 표시 이름, 게시자 표시 이름, 패키지 패밀리 이름 | 보조(이름만) |
| 시작 메뉴 바로 가기 | `%APPDATA%\Microsoft\Windows\Start Menu\Programs`, `%ProgramData%\…\Start Menu\Programs`의 `.lnk`(`IShellLinkW`로 대상 풀기, 개수·시간 상한) | 바로 가기 이름, 대상 exe 경로 | 보조 |
| 패키지 관리자 | `%USERPROFILE%\scoop\apps\*`(+`%SCOOP%`), `%LOCALAPPDATA%\Microsoft\WinGet\Packages\*`, `%ProgramData%\chocolatey\lib\*` | 폴더 이름 | 보조 |
| 실행 중 프로세스 | Toolhelp32 + `QueryFullProcessImageNameW` | exe 경로·이름 | 보조(포터블 앱 단서) |

- **핵심 소스**는 "설치 흔적 없음"을 말하는 데 필요하다. 핵심 소스 하나라도 `Failed`나 `Partial`이면 그 스캔에서는 **"설치 흔적 없음"을 하나도 달지 않는다.** 모두 "판단 못함: 설치 목록 일부를 읽지 못함(Steam 라이브러리 E:\ 연결 안 됨)"이 된다. 보조 소스의 실패는 "설치됨" 근거가 줄 뿐이므로, 상태를 요약에만 적는다.
- **지원하지 않는 런처 감지**: Battle.net(`%ProgramData%\Battle.net`), EA app(`%ProgramData%\EA Desktop`), Riot(`%ProgramData%\Riot Games`), Rockstar, itch(`%APPDATA%\itch`), Xbox(`XboxGames` 폴더) 같은 런처가 있으면 그 런처로 설치한 게임은 확인할 수 없다. 이때 "설치 흔적 없음"은 그대로 달되 문구를 "확인한 설치 목록에 없음(확인 못 한 런처: Battle.net)"으로 바꾼다. 경고 모달에도 같은 줄을 넣는다. 지원 런처를 늘리는 일은 `apps.json`과 소스 모듈을 더하는 것으로 끝나게 만든다.
- **잘못된 설치 위치 거르기**(R2-15 확장): `InstallLocation`·`DisplayIcon`·`UninstallString`에서 얻은 폴더는 다음 경우 버린다. 드라이브 루트, 사용자 폴더 루트, 기준 폴더 자체(`%LOCALAPPDATA%`·`%APPDATA%`·LocalLow·`Program Files`), `C:\Windows` 아래(`Installer\{GUID}`, `System32\msiexec.exe` 포함), 공유 회사 상위 폴더(바로 아래에 다른 앱 설치 위치가 둘 이상인 폴더). 잘못 설치한 앱이 `InstallLocation = C:\`를 적어도, 모든 폴더가 "설치 폴더"로 막히거나 엉뚱하게 이어지지 않게 하기 위해서다. 버린 개수는 요약에 남긴다.
- 경로 값은 `REG_EXPAND_SZ`를 펼치고, 따옴표와 인자(`"C:\x\app.exe",0`, `/uninstall`)를 떼고, `paths::resolve`(8.3 펼침, `\\?\Volume{…}` → 드라이브 문자)로 바꾼 뒤 `CanonPath`로 비교한다. 해석하지 못한 값은 그 항목의 경로 근거만 버린다. 이름 근거는 남긴다.
- **시간 상한**: 인벤토리 전체는 5초 안에 끝나야 한다. 넘으면 남은 소스를 `Failed(시간 초과)`로 둔다. 바로 가기 풀기는 최대 2,000개, 1초다. 스캔(walk)이 인벤토리를 기다리지 않게 둘을 나란히 돌리고, tidy 직전에 합친다.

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
- **요약 줄**: 표 위 안내 줄에 소스 상태를 보여 준다. "설치 목록: 레지스트리 ✓ · Steam ✓ · Epic 없음 · GOG 없음 · 확인 못 한 런처: Battle.net". 핵심 소스가 실패했으면 "설치 목록 일부를 읽지 못해 '설치 흔적 없음' 판단을 멈췄습니다(이유)".
- **설치 폴더**: "앱 제거" 칸, "설치된 앱 <이름>의 설치 폴더입니다. 앱 제거 화면에서 지우세요."
- 툴팁: 맞춘 근거(어느 소스의 어느 이름과 맞았는지), 확인한 소스, 마지막 변경일.
- 문구 원칙: "사용 안 함", "삭제된 앱", "지워도 됨"이라고 쓰지 않는다. 확인한 사실("목록에 없음", "N일 동안 바뀌지 않음")만 쓴다(설계 문서 R2-14와 같은 원칙).

## 격리 직전 재검사 (M4 S3에 더함)

스캔과 격리 사이에 사용자가 게임을 다시 설치할 수 있다.
- 후보 폴더를 격리하기 직전에 인벤토리를 다시 모은다(항목마다가 아니라 격리 요청마다 한 번).
- 이제 "설치됨"이나 "설치 폴더"가 됐다면 격리를 거부하고 이유를 보여 준다("스캔 뒤 설치됨: <이름>").
- 고를 때 "설치 흔적 없음"이었던 항목인데 다시 모으기에서 핵심 소스가 실패하면 거부한다("설치 목록을 다시 확인하지 못함"). 사용자가 그 표시를 보고 골랐을 수 있기 때문이다. 다른 표시였던 항목은 재검사 실패로 거부하지 않는다. 이 기능이 없을 때와 같다.
- `action_log`에 고를 때의 `app_link` 상태와 재검사 결과를 남긴다.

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
- **선택(T11)과의 관계**: `selection::start`의 선택 불가 이유에 `InstalledApp`이 더해질 뿐이다. 자동 체크 대상은 내장 규칙 "안전"뿐이라 자동으로 빠진다. 잔여 모음 구역의 묶음 체크는 화면과 Rust 둘 다에서 거부한다(`Refusal::GroupNotAllowed`). 화면만 막으면 커맨드로 우회될 수 있다.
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
16. **개인정보.** 설치된 앱 목록은 기기 밖으로 나가지 않는다. 스캔 기록에 앱 이름을 남기지 않고, M5 AI에는 상태만 보낸다.
17. **자기 자신.** ClearCache의 데이터 폴더와 격리함은 후보에서 뺀다.
18. **Unity·Unreal 엔진 자체.** `LocalLow\Unity`, `%LOCALAPPDATA%\UnrealEngine`처럼 엔진·편집기가 만드는 폴더는 게임 데이터가 아니다. `generic`/`skip`에 둔다.
19. **런처 캐시.** Steam·Epic의 자체 캐시(`%LOCALAPPDATA%\Steam\htmlcache`, `EpicGamesLauncher\Saved\webcache`)는 이 기능이 아니라 규칙 DB가 다룰 일이다. 이 기능은 앱 단위 폴더만 본다.
20. **같은 폴더에 표시가 둘 생기지 않게.** 회사 폴더는 요약만, 자식은 개별 표시다. 부모·자식 동시 선택은 지금처럼 배제된다(T11).

## 작업 목록

크기는 human / CC 기준 추정이다. 각 작업은 앞 작업에 의존한다(L3·L4는 나란히 가능).

- [ ] **L0 (P1, ~2시간 / ~15분)** — eng 리뷰. 이 문서의 결정(핵심/보조 소스, 추가 확인 세 가지, 묶음 체크 금지, 재검사)을 확정하고 미결(아래)을 정한다.
- [ ] **L1 (P1, ~1일 / ~40분)** — `apps.json`(스키마, 버전, 라이선스), `AppEnv` 트레이트와 `FakeAppEnv`, `AppInventory` 타입, 소스 상태 모델. 테스트: 파일 읽기 실패 시 기능 꺼짐.
- [ ] **L2 (P1, ~2일 / ~1시간)** — 핵심 소스: Uninstall(두 뷰·HKCU·MUI·경로 해석·R2-15 거르기), `Programs\*`, Steam(VDF 파서, 라이브러리, 외장 드라이브 `Partial`), Epic, GOG, Ubisoft. 테스트: 소스마다 정상·없음·깨짐·일부 실패, 엉터리 `InstallLocation` 표, VDF 무작위 입력에서 패닉 없음.
- [ ] **L3 (P2, ~1일 / ~40분)** — 보조 소스: 스토어 앱(WinRT), 시작 메뉴 바로 가기(개수·시간 상한), scoop·winget·choco, 실행 중 프로세스, 지원하지 않는 런처 감지. 테스트: 시간 초과 시 실패 상태.
- [ ] **L4 (P1, ~1일 / ~40분)** — `names.rs` 정규화·맞추기와 `link.rs` 판정. 테스트: 판정 표(경로 일치 → 설치 폴더, 이름 단계마다 설치됨, 회사만 맞음, GUID·일반 이름 → 판단 못함, 최근 변경·실행 파일·핵심 소스 실패마다 "설치 흔적 없음"이 안 됨). 일부러 끄는 검사: 추가 확인 셋을 하나씩 빼면 각각 실패하는지.
- [ ] **L5 (P1, ~1일 / ~40분)** — 스캔 연결: 후보 자리 노드 유지(`min_bytes`), 후보마다 실행 파일·세이브 수, 인벤토리 스레드와 `join`, `annotate`, `Blocked::InstalledApp`, `ScanSummary.apps`, 스캔 기록. 테스트(TestZone 픽스처 + `FakeAppEnv`): 가짜 LocalAppData·LocalLow 구조에서 표시 네 가지가 모두 나옴, 회사 폴더 요약, 보호·규칙 폴더에는 표시 없음, 기준 폴더 해석 실패 시 표시 없음, 노드 수·메모리 측정(검증 4-1 방식).
- [ ] **L6 (P1, ~1일 / ~40분)** — 화면: 근거 줄, 모음 구역(묶음 체크 금지, 나눠 보여 주기), 요약 줄 소스 상태, 툴팁, 경고 모달 문구·세이브 강한 경고, 설치 폴더 칸. Rust의 묶음 거부(`GroupNotAllowed`). Vitest.
- [ ] **L7 (P1, ~1일 / ~40분)** — M4 재검사 연결: 격리 요청마다 인벤토리 다시 모으기, `recheck`, 거부 이유, `action_log`. 테스트: 스캔 뒤 설치됨 → 거부, 재확인 실패 → "설치 흔적 없음"이었던 것만 거부.
- [ ] **L8 (P1, ~2시간 / ~15분)** — 검증: 소유자 PC와 노트북에서 "설치 흔적 없음" 목록을 뽑아 **소유자가 하나씩 확인**한다. 합격 기준: 소유자가 지금 쓰는 앱의 폴더가 "설치 흔적 없음"으로 나온 경우 0건. 한 건이라도 있으면 원인(소스 누락, 이름 맞추기)을 고치고 다시 잰다. 인벤토리 시간, 후보 수, 메모리를 기록한다. 그 뒤 SPEC에 반영한다(판정 모델, 화면, S3 재검사, 개발 단계 표).

## 미결 (L0에서 정함)

- U-L1: `idle_days` 기본값(90일 제안)과 `min_bytes`(100 MiB 제안). 설정 화면(M6)에서 바꿀 수 있게 할지.
- U-L2: Roaming(`%APPDATA%`)을 처음부터 넣을지. Electron 앱 데이터가 많아 표시가 많아지지만, 설치된 앱과 잘 맞는다.
- U-L3: Battle.net(`product.db`, protobuf)·EA app·Riot을 지원할지, 감지만 할지(지금 제안은 감지만).
- U-L4: BAM(`HKLM\SYSTEM\CurrentControlSet\Services\bam\State\UserSettings\<SID>`)을 관리자 없이 읽을 수 있으면, 마지막 실행 근거로 쓸지(Q1의 남은 조사).
- U-L5: `Documents\My Games`, `Saved Games`(`FOLDERID_SavedGames`)는 개인 폴더·세이브라 후보에서 빼는 것을 제안. 보여 주기만 할지.
