# Scans the same folder with the M2 build and with today's build with rules off (`--no-rules`),
# then compares the two trees (scripts/bench/compare_scan_json.py). For the T8 checks on each
# PC. Without -Root it scans your real user folder, read-only: the scan never moves or deletes.
#
#   powershell -File scripts/bench/compare_m2.ps1 [-Root <folder>] [-ThresholdMib 100] [-Commit 32e1962]
#
# -ThresholdMib lowers the 1 GB row threshold so more folders become rows and get compared.
#
# Needs git, Rust (cargo) and Python. The first run builds the M2 commit in a temporary
# worktree (several minutes); later runs reuse the build cache in %TEMP%.

param(
    [string] $Root = "",
    [int] $ThresholdMib = 0,
    [string] $Commit = "32e1962"
)
$ErrorActionPreference = "Stop"

$repo = (git rev-parse --show-toplevel).Trim()
$work = Join-Path $env:TEMP "clearcache-compare"
$wt = Join-Path $env:TEMP "clearcache-m2-example"
$m2Target = Join-Path $env:TEMP "clearcache-m2-target"
New-Item -ItemType Directory -Force $work | Out-Null

function Build-Example([string] $dir, [string] $targetDir) {
    # The Tauri build script wants the frontend output folder (`dist`, git-ignored) to exist;
    # a fresh clone has none, and the scan example does not use it.
    $dist = Join-Path $dir "dist"
    if (-not (Test-Path $dist)) {
        New-Item -ItemType Directory $dist | Out-Null
        Set-Content -Path (Join-Path $dist "index.html") -Value "<!doctype html>" -Encoding ascii
    }
    Push-Location (Join-Path $dir "src-tauri")
    try {
        $env:CARGO_TARGET_DIR = $targetDir
        cargo build --release --example scan
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed in $dir" }
    } finally {
        Remove-Item Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue
        Pop-Location
    }
    return (Join-Path $targetDir "release\examples\scan.exe")
}

# 1. Both builds.
if (Test-Path $wt) { git -C $repo worktree remove --force $wt }
git -C $repo worktree add --detach $wt $Commit | Out-Null
try {
    $m2Exe = Build-Example $wt $m2Target
    $m2Copy = Join-Path $work "scan-m2.exe"
    Copy-Item $m2Exe $m2Copy -Force
} finally {
    git -C $repo worktree remove --force $wt
}
$newExe = Build-Example $repo (Join-Path $repo "src-tauri\target")

# 2. Both scans, one right after the other.
function Run-Scan([string] $exe, [string] $arguments, [string] $outFile, [bool] $setProfile) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $exe
    $psi.Arguments = $arguments
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    # The scan writes UTF-8; the default here is the console code page (cp949 on Korean
    # Windows), which garbles non-ASCII folder names.
    $psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8
    $psi.StandardErrorEncoding = [System.Text.Encoding]::UTF8
    if ($setProfile) { $psi.EnvironmentVariables["USERPROFILE"] = $Root }
    $p = [System.Diagnostics.Process]::Start($psi)
    $stdout = $p.StandardOutput.ReadToEndAsync()
    $stderr = $p.StandardError.ReadToEndAsync()
    $p.WaitForExit()
    if ($p.ExitCode -ne 0) { throw "scan failed ($($p.ExitCode)): $($stderr.Result)" }
    [System.IO.File]::WriteAllText($outFile, $stdout.Result)
    $line = ($stderr.Result -split "`n" | Where-Object { $_ -like "target=*" } | Select-Object -Last 1)
    Write-Host "  $line"
}

$extra = if ($ThresholdMib -gt 0) { " --threshold-mib $ThresholdMib" } else { "" }
$m2Json = Join-Path $work "m2.json"
$newJson = Join-Path $work "new.json"
if ($Root) {
    # M2 had no --root: it scanned USERPROFILE, so point that at the folder.
    Write-Host "M2 ($Commit) scanning $Root"
    Run-Scan $m2Copy "--target user_home --json$extra" $m2Json $true
    Write-Host "today (--no-rules) scanning $Root"
    Run-Scan $newExe "--root `"$Root`" --no-rules --json$extra" $newJson $false
} else {
    Write-Host "M2 ($Commit) scanning the user folder"
    Run-Scan $m2Copy "--target user_home --json$extra" $m2Json $false
    Write-Host "today (--no-rules) scanning the user folder"
    Run-Scan $newExe "--target user_home --no-rules --json$extra" $newJson $false
}

# 3. Compare. Folder names are printed, so the output must not use the console code page.
$env:PYTHONIOENCODING = "utf-8"
python (Join-Path $repo "scripts\bench\compare_scan_json.py") $m2Json $newJson
$code = $LASTEXITCODE
Write-Host "outputs kept in $work"
exit $code
