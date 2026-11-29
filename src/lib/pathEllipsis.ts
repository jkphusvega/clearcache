// Middle ellipsis for paths (design review 6B): keep the drive and first folder and as many
// trailing components as fit, replace the middle with "…". The last component (the folder's
// own name) is never cut. The full path goes in the tooltip.

const SEP = "\\";
const DOTS = "…";

export function middleEllipsis(path: string, maxChars: number): string {
  if (path.length <= maxChars) return path;
  const parts = path.split(SEP);
  const last = parts[parts.length - 1];
  if (parts.length <= 2) return path;
  const head = parts.slice(0, 2).join(SEP);
  const tail: string[] = [last];
  for (let i = parts.length - 2; i >= 2; i--) {
    const next = [parts[i], ...tail];
    if (`${head}${SEP}${DOTS}${SEP}${next.join(SEP)}`.length > maxChars) break;
    tail.unshift(parts[i]);
  }
  const withHead = `${head}${SEP}${DOTS}${SEP}${tail.join(SEP)}`;
  if (withHead.length <= maxChars) return withHead;
  // Not even the head fits: the name alone, marked as shortened.
  return `${DOTS}${SEP}${last}`;
}
