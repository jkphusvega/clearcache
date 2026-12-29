// Dev server only (see backend.ts): answers the scan commands from a saved `scan --json`
// output, `dev/dev-scan.json` (git-ignored, served at `/dev-scan.json` by the dev server only;
// make it with the `scan` example on a TestZone fixture, not a real user folder).
import type { Overview, ScanResult, ScanTarget } from "../types";

let saved: ScanResult | null = null;

async function load(): Promise<ScanResult> {
  const res = await fetch("/dev-scan.json");
  if (!res.ok) throw new Error("dev/dev-scan.json 없음: scan 예제의 --json 출력을 저장하세요");
  return (await res.json()) as ScanResult;
}

export async function mockInvoke<T>(cmd: string): Promise<T> {
  switch (cmd) {
    case "list_scan_targets": {
      const t: ScanTarget = {
        id: "user_home",
        kind: "user_home",
        label: "사용자 폴더 (개발용 예시)",
        root_display: "dev-scan.json",
        fs: "NTFS",
        total_bytes: null,
        free_bytes: null,
        removable: false,
      };
      return [t] as T;
    }
    case "start_scan":
      saved = await load();
      return saved.summary as T;
    case "get_scan_result":
      return saved as T;
    case "list_quarantine": {
      // An empty quarantine: the screen can be looked at, nothing moves outside the app.
      const o: Overview = { blocked: null, entries: [], receipts: [], taking_bytes: 0, old_count: 0, old_bytes: 0 };
      return o as T;
    }
    default:
      return undefined as T;
  }
}
