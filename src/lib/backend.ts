// The one door to Rust. Inside Tauri it is `invoke` and `Channel`. On the Vite dev server
// in a plain browser (screen review without the app) it serves a saved scan result from
// `dev/dev-scan.json` instead (served by the dev server only, see vite.config.ts). `import.meta.env.DEV` is false in a release build, so the
// bundler drops that path and `devMock` is not in it.
import { Channel, invoke as tauriInvoke } from "@tauri-apps/api/core";

function outsideTauri(): boolean {
  return !("__TAURI_INTERNALS__" in window);
}

export interface EventChannel<T> {
  onmessage: (message: T) => void;
}

export function makeChannel<T>(): EventChannel<T> {
  if (import.meta.env.DEV && outsideTauri()) return { onmessage: () => {} };
  return new Channel<T>();
}

export async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (import.meta.env.DEV && outsideTauri()) {
    const { mockInvoke } = await import("./devMock");
    return mockInvoke<T>(cmd);
  }
  return tauriInvoke<T>(cmd, args);
}
