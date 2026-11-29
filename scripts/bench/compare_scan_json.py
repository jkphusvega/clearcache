"""Compares two `scan --json` outputs the way the M2 golden test does
(src-tauri/src/core/scan/tests_m2_golden.rs `normalise`): rest rows (M3) are dropped, paths are
made relative to the scanned root, and the same fields are compared row by row.

    python scripts/bench/compare_scan_json.py m2.json new.json

Exit code 0 when the trees match, 1 when they differ. A live folder changes between two runs
(browser caches, logs), so a real-folder comparison lists differences for a person to judge.
"""

import json
import re
import sys

FIELDS = [
    "name", "logical_bytes", "files", "exclusive_bytes", "shared_bytes", "unverified_files",
    "accounting", "partial", "skipped_descendants", "top_exts", "last_modified", "tag",
    "is_file", "is_link", "in_sync_root", "read_only_volume",
]
SUMMARY = ["total_logical_bytes", "files", "skipped_count", "cloud_only_files",
           "accounting_status", "threshold_bytes"]


def load(path):
    with open(path, encoding="utf-8-sig") as f:
        return json.load(f)


def normalise(v):
    nodes = v["nodes"]
    root = nodes[0]["path"]

    def rel(p):
        if p.lower().startswith(root.lower()):
            p = p[len(root):]
        return p.lstrip("\\")

    rows = {}
    order = []
    for n in nodes:
        if n.get("kind") == "rest":
            continue
        key = rel(n["path"]) + ("\0" + n["name"] if n.get("tag") else "")
        parent = rel(nodes[n["parent_id"]]["path"]) if n["parent_id"] is not None else None
        row = {"parent": parent}
        for f in FIELDS:
            row[f] = n.get(f)
        if n["parent_id"] is None:
            row["name"] = "<root>"
        rows[key] = row
        order.append(key)
    skipped = sorted(
        (rel(k["path"]), re.sub(r"^.*(\(os error \d+\)).*$", r"\1", k["reason"]))
        for k in v["skipped"]
    )
    summary = {k: v["summary"].get(k) for k in SUMMARY}
    return summary, rows, order, skipped


def gib(b):
    return f"{b / 2**30:.2f} GiB" if isinstance(b, int) else str(b)


def main():
    a_path, b_path = sys.argv[1], sys.argv[2]
    sa, ra, oa, ka = normalise(load(a_path))
    sb, rb, ob, kb = normalise(load(b_path))
    problems = 0

    print(f"A = {a_path}\nB = {b_path}\n")
    for k in SUMMARY:
        mark = "" if sa[k] == sb[k] else "   <-- differs"
        problems += bool(mark)
        print(f"summary.{k}: A={sa[k]} B={sb[k]}{mark}")

    only_a = [k for k in oa if k not in rb]
    only_b = [k for k in ob if k not in ra]
    both = [k for k in oa if k in rb]
    field_diffs = []
    for k in both:
        for f in ["parent"] + FIELDS:
            if ra[k][f] != rb[k][f]:
                field_diffs.append((k, f, ra[k][f], rb[k][f]))
    same_order = [k for k in oa if k in rb] == [k for k in ob if k in ra]

    print(f"\nrows: A={len(oa)} B={len(ob)} both={len(both)} only A={len(only_a)} only B={len(only_b)}")
    print(f"row order of shared rows: {'same' if same_order else 'DIFFERENT'}")
    for title, keys, rows in [("only in A", only_a, ra), ("only in B", only_b, rb)]:
        if keys:
            print(f"\n{title}:")
            for k in keys[:30]:
                print(f"  {k or '<root>'}  {gib(rows[k]['logical_bytes'])}")
            if len(keys) > 30:
                print(f"  ... {len(keys) - 30} more")
    if field_diffs:
        print("\nfield differences:")
        for k, f, x, y in field_diffs[:60]:
            print(f"  {k or '<root>'} .{f}: A={x} B={y}")
        if len(field_diffs) > 60:
            print(f"  ... {len(field_diffs) - 60} more")
    if ka != kb:
        print(f"\nskipped lists differ: A={len(ka)} B={len(kb)}")
        for x in sorted(set(ka) ^ set(kb))[:20]:
            print(f"  {'A' if x in ka else 'B'}: {x}")
    problems += len(only_a) + len(only_b) + len(field_diffs) + (ka != kb) + (not same_order)
    print("\nRESULT:", "same" if problems == 0 else f"{problems} difference(s)")
    return 0 if problems == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
