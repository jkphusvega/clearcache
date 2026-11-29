import type { ScanProgress } from "../types";
import { formatBytes, formatDuration } from "../lib/format";

interface Props {
  progress: ScanProgress | null;
  /** Bytes in use on the drive, when scanning a whole drive: gives the walk a real fraction. */
  expectedBytes: number | null;
}

export function ProgressBar({ progress, expectedBytes }: Props) {
  if (!progress) return null;
  const walking = progress.phase === "walk";
  const fraction = walking && expectedBytes ? Math.min(1, progress.bytes / expectedBytes) : null;

  return (
    <div className="border-b border-line bg-surface px-6 py-2.5 text-xs text-fg-secondary" aria-live="polite">
      <div className="flex items-baseline justify-between gap-4">
        <span className="font-medium text-fg-strong">
          {walking ? "폴더 크기 훑는 중" : "확보량 계산 중"}
        </span>
        <span className="tabular-nums">
          파일 {progress.files.toLocaleString()}개
          {walking && ` · ${formatBytes(progress.bytes)}`} · {formatDuration(progress.elapsed_ms)}
        </span>
      </div>
      <div className="mt-1.5 h-1 overflow-hidden rounded-full bg-track">
        {fraction != null ? (
          <div className="h-full bg-busy-fill transition-[width]" style={{ width: `${Math.round(fraction * 100)}%` }} />
        ) : (
          <div className="h-full w-1/3 animate-pulse rounded-full bg-busy-fill" />
        )}
      </div>
      {/* The current folder changes many times a second: a tooltip would only flicker. */}
      <div className="mt-1 truncate text-fg-muted">{progress.current || " "}</div>
    </div>
  );
}
