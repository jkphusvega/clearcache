// Runs after `vite build` (package.json "build", which `tauri build` runs first). The release
// bundle may hold only `index.html` and `assets/`: anything else, such as a saved dev scan
// (`dev-scan*.json`, audit C-1), would ship inside the app.
import { readdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

// fileURLToPath decodes spaces and non-ASCII names (fix review F-1).
const dist = fileURLToPath(new URL("../dist/", import.meta.url));
const allowed = (rel) => rel === "index.html" || /^assets\/[^/]+\.(js|css|svg|png|woff2?)$/.test(rel);

function walk(dir, prefix = "") {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
    e.isDirectory() ? walk(join(dir, e.name), `${prefix}${e.name}/`) : [`${prefix}${e.name}`],
  );
}

const files = walk(dist);
const bad = files.filter((f) => !allowed(f) || /dev-scan/i.test(f));
if (bad.length > 0 || !files.includes("index.html")) {
  console.error(`check-dist: unexpected files in dist: ${bad.join(", ") || "(index.html missing)"}`);
  process.exit(1);
}
console.log(`check-dist: ok (${files.length} files)`);
