// M6 cleanup cards: what to do with a row ClearCache will not clean itself (official tool,
// uninstall, virtual disk). Rust decides which card a row gets (`FlatNode.task`); the words live
// here. A card only explains, copies text and opens a fixed Settings page: the app never runs a
// command (SPEC 1-1 (2), eng review E1).
import type { SettingsPage, Task } from "../types";

export interface TaskStep {
  text: string;
  /** Text the [복사] button copies. Never run by the app. */
  command?: string;
}

export interface TaskCard {
  title: string;
  steps: TaskStep[];
  /** The Settings page [설정 열기] opens (Rust maps it to one fixed address). */
  settings?: SettingsPage;
  caution?: string;
}

export const TASK_BUTTON = "정리 방법";
export const OPEN_SETTINGS = "설정 열기";
export const SETTINGS_FAILED = "설정을 열지 못했습니다";
export const COPY = "복사";
export const COPIED = "복사함";
export const COPY_FAILED = "복사하지 못했습니다. 글자를 직접 선택해 복사하세요.";
export const TASK_END = "ClearCache는 이 작업을 대신 하지 않습니다. 정리한 뒤 다시 스캔하세요.";

const ADMIN_TERMINAL = "시작 단추를 오른쪽 클릭하고 [터미널(관리자)]를 엽니다(Windows 10은 [Windows PowerShell(관리자)]).";
const TEMP_FILES = "설정 > 시스템 > 저장소 > 임시 파일";

/** A PowerShell single-quoted string. PowerShell also reads the curly single quotes as quotes, so
 * every one of them is doubled too (eng review E6). */
export function psQuote(text: string): string {
  return `'${text.replace(/['\u2018\u2019\u201A\u201B]/g, "$&$&")}'`;
}

/** The card for a row. `path` is the row's folder (used by the virtual disk card). */
export function taskCard(task: Task, path: string): TaskCard {
  switch (task) {
    case "windows_old":
      return {
        title: "이전 Windows 설치 파일 정리",
        steps: [{ text: `${TEMP_FILES}에서 "이전 Windows 설치"를 체크하고 [파일 제거]를 누릅니다.` }],
        settings: "storage",
        caution: "지우면 이전 버전의 Windows로 되돌릴 수 없습니다.",
      };
    case "component_store":
      return {
        title: "구성 요소 저장소(WinSxS) 정리",
        steps: [
          { text: ADMIN_TERMINAL },
          { text: "실제로 줄일 수 있는 크기를 확인합니다.", command: "Dism.exe /Online /Cleanup-Image /AnalyzeComponentStore" },
          { text: "정리합니다. 몇 분 걸릴 수 있습니다.", command: "Dism.exe /Online /Cleanup-Image /StartComponentCleanup" },
        ],
        caution:
          "이 폴더의 크기는 다른 곳과 함께 쓰는 파일(하드 링크)까지 세어 실제보다 크게 보입니다. 폴더를 직접 지우거나 옮기면 Windows가 망가집니다.",
      };
    case "update_downloads":
      return {
        title: "Windows 업데이트 파일 정리",
        steps: [{ text: `${TEMP_FILES}에서 "Windows 업데이트 정리"와 "배달 최적화 파일"을 체크하고 [파일 제거]를 누릅니다.` }],
        settings: "storage",
        caution: "업데이트를 설치하는 중이면 끝난 뒤에 하세요.",
      };
    case "windows_temp":
      return {
        title: "Windows 임시 파일 정리",
        steps: [{ text: `${TEMP_FILES}에서 "임시 파일"을 체크하고 [파일 제거]를 누릅니다.` }],
        settings: "storage",
      };
    case "crash_dumps":
      return {
        title: "오류 덤프 파일 정리",
        steps: [
          { text: `${TEMP_FILES}에서 "시스템 오류 메모리 덤프 파일"을 체크하고 [파일 제거]를 누릅니다.` },
          { text: "목록에 없으면 디스크 정리를 열고 [시스템 파일 정리]에서 고릅니다.", command: "cleanmgr" },
        ],
        settings: "storage",
        caution: "오류 원인을 조사하는 중이면 덤프 파일을 먼저 보관하세요.",
      };
    case "hibernation":
      return {
        title: "최대 절전 파일(hiberfil.sys) 끄기",
        steps: [
          { text: ADMIN_TERMINAL },
          { text: "최대 절전을 끕니다. 파일이 바로 사라집니다.", command: "powercfg /h off" },
          { text: "다시 켜려면 같은 곳에서 실행합니다.", command: "powercfg /h on" },
        ],
        caution: "최대 절전 모드와 빠른 시작이 함께 꺼집니다.",
      };
    case "uninstall_app":
      return {
        title: "앱 제거로 정리",
        steps: [{ text: "설정 > 앱 > 설치된 앱에서 이 폴더의 앱을 찾아 [제거]를 누릅니다." }],
        settings: "apps_features",
        caution: "폴더를 직접 지우면 앱이 망가지고 설치 목록에도 남습니다.",
      };
    case "virtual_disk":
      return {
        title: "가상 디스크 줄이기",
        steps: [
          { text: "Docker Desktop이면 켜진 상태에서 멈춘 컨테이너와 쓰지 않는 이미지를 먼저 지웁니다(선택).", command: "docker system prune" },
          { text: "Docker Desktop을 종료하고 WSL 배포판을 모두 끕니다.", command: "wsl --shutdown" },
          {
            text: "관리자 PowerShell에서 이 폴더의 .vhdx·.vhd 파일을 줄입니다(Hyper-V가 있는 Windows Pro 이상).",
            command: `Get-ChildItem -LiteralPath ${psQuote(path)} -File | Where-Object Extension -in '.vhdx','.vhd' | ForEach-Object { Optimize-VHD -Path $_.FullName -Mode Full }`,
          },
          {
            text: 'Windows Home이면 관리자 터미널에서 diskpart를 열고 파일마다 select vdisk file="파일 경로", attach vdisk readonly, compact vdisk, detach vdisk 순서로 실행합니다.',
          },
          { text: ".vmdk·.vdi·.qcow2 디스크는 그 가상 머신 프로그램의 디스크 압축 기능을 쓰세요." },
        ],
        caution: "파일을 직접 지우면 그 안의 배포판·컨테이너·가상 머신이 모두 사라집니다.",
      };
  }
}
