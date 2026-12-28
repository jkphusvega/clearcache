"""Fixture for M3 verification 4-2 (eng review D21): pnpm projects sharing one store.

pnpm is not needed: this lays out what `pnpm install` leaves on Windows, without the network.

    C:\\ClearCache_TestZone\\bench-pnpm-<N>\\
      .pnpm-store\\v3\\files\\XX\\<hash>                    content-addressed store files
      projects\\pNN\\.git\\HEAD, package.json, pnpm-lock.yaml
      projects\\pNN\\node_modules\\.pnpm\\<pkg>@1.0.0\\node_modules\\<pkg>\\...   hard links to the store
      projects\\pNN\\node_modules\\<pkg>                     junction to the folder above

Every project has the same dependencies, so each store file has N + 1 links. Sizes are seeded,
so the same arguments give the same fixture.

    python scripts/bench/make_pnpm_fixture.py [--projects 10] [--packages 300] [--files 100]
"""

import _winapi
import argparse
import hashlib
import os
import random
import shutil

BASE = r"C:\ClearCache_TestZone"


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--projects", type=int, default=10)
    ap.add_argument("--packages", type=int, default=300)
    ap.add_argument("--files", type=int, default=100, help="files per package")
    args = ap.parse_args()

    root = os.path.join(BASE, f"bench-pnpm-{args.projects}")
    if os.path.exists(root):
        shutil.rmtree(root)
    rng = random.Random(42)

    # The store: one file per (package, file), content-addressed by a made-up hash.
    store = os.path.join(root, ".pnpm-store", "v3", "files")
    files: list[tuple[str, str]] = []  # (store path, path inside the package)
    total = 0
    for p in range(args.packages):
        for f in range(args.files):
            h = hashlib.sha1(f"{p}/{f}".encode()).hexdigest()
            path = os.path.join(store, h[:2], h[2:])
            os.makedirs(os.path.dirname(path), exist_ok=True)
            size = min(int(rng.expovariate(1 / 4000)), 200_000)
            with open(path, "wb") as out:
                out.write(b"x" * size)
            total += size
            inner = "package.json" if f == 0 else os.path.join("lib", f"m{f // 20}", f"f{f}.js")
            files.append((path, os.path.join(f"pkg{p:03d}", inner)))

    for i in range(args.projects):
        proj = os.path.join(root, "projects", f"p{i:02d}")
        os.makedirs(os.path.join(proj, ".git"))
        with open(os.path.join(proj, ".git", "HEAD"), "w") as out:
            out.write("ref: refs/heads/main\n")
        for name in ("package.json", "pnpm-lock.yaml"):
            with open(os.path.join(proj, name), "w") as out:
                out.write("{}\n")
        nm = os.path.join(proj, "node_modules")
        for src, inner in files:
            pkg = inner.split(os.sep)[0]
            dst = os.path.join(nm, ".pnpm", f"{pkg}@1.0.0", "node_modules", inner)
            os.makedirs(os.path.dirname(dst), exist_ok=True)
            os.link(src, dst)
        for p in range(args.packages):
            pkg = f"pkg{p:03d}"
            _winapi.CreateJunction(
                os.path.join(nm, ".pnpm", f"{pkg}@1.0.0", "node_modules", pkg),
                os.path.join(nm, pkg),
            )

    print(
        f"{root}: {args.projects} projects, store {len(files)} files "
        f"({total / 2**20:.1f} MiB), {len(files) * args.projects} links, "
        f"{args.packages * args.projects} junctions"
    )


if __name__ == "__main__":
    main()
