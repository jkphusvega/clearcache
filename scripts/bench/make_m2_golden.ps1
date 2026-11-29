# Writes src-tauri/src/core/scan/testdata/m2_golden.json: the shared fixture code
# (src-tauri/src/core/scan/tests_m2_golden.rs) run on the M2 commit, so the test
# `m2_golden_rule_free_output_matches_m2_commit` compares today's rule-free scan with what M2
# actually produced. Run it again only if the fixture code changes.
#
#   powershell -File scripts/bench/make_m2_golden.ps1 [-Commit 32e1962]

param([string] $Commit = "32e1962")
$ErrorActionPreference = "Stop"

$repo = (git rev-parse --show-toplevel).Trim()
$wt = Join-Path $env:TEMP "clearcache-m2-golden"
$target = Join-Path $env:TEMP "clearcache-m2-target"
$out = Join-Path $repo "src-tauri\src\core\scan\testdata\m2_golden.json"

if (Test-Path $wt) { git -C $repo worktree remove --force $wt }
git -C $repo worktree add --detach $wt $Commit | Out-Null
try {
    $scan = Join-Path $wt "src-tauri\src\core\scan"
    Copy-Item (Join-Path $repo "src-tauri\src\core\scan\tests_m2_golden.rs") $scan
    $decl = "`n#[path = `"tests_m2_golden.rs`"]`nmod m2_golden;`n"
    [System.IO.File]::AppendAllText((Join-Path $scan "tests.rs"), $decl)
    # The Tauri build script wants the frontend output folder to exist.
    $dist = Join-Path $wt "dist"
    if (-not (Test-Path $dist)) {
        New-Item -ItemType Directory $dist | Out-Null
        Set-Content -Path (Join-Path $dist "index.html") -Value "<!doctype html>" -Encoding ascii
    }
    New-Item -ItemType Directory -Force (Split-Path $out) | Out-Null
    $env:M2_GOLDEN_OUT = $out
    $env:CARGO_TARGET_DIR = $target
    Push-Location (Join-Path $wt "src-tauri")
    try {
        cargo test --lib core::scan::tests::m2_golden::write_golden -- --ignored --exact
        if ($LASTEXITCODE -ne 0) { throw "cargo test on $Commit failed ($LASTEXITCODE)" }
    } finally {
        Pop-Location
    }
    Write-Host "wrote $out from $Commit"
} finally {
    git -C $repo worktree remove --force $wt
}
