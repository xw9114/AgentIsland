# [agentisland] The one acceptance gate, run the same way locally and in CI:
#
#   powershell -ExecutionPolicy Bypass -File scripts/verify.ps1     (from windows/)
#
# It stops at the first failing step. Keep the Node list in step with upstream's
# windows.yml when syncing: CI only calls this script, so a test missing here is
# a test nobody runs. ASCII only: Windows PowerShell 5.1 reads a file without a
# BOM in the ANSI code page.
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
$results = New-Object System.Collections.Generic.List[object]

function Invoke-Gate([string]$Name, [scriptblock]$Body) {
    Write-Host "`n==> $Name" -ForegroundColor Cyan
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $failure = $null
    try { & $Body } catch { $failure = $_ }
    $results.Add([pscustomobject]@{ Step = $Name; Ok = ($null -eq $failure); Seconds = [math]::Round($watch.Elapsed.TotalSeconds, 1) })
    if ($failure) { throw "$Name - $($failure.Exception.Message)" }
}

# Native command, failing the gate on a non-zero exit.
function Invoke-Native([string]$Exe, [string[]]$Arguments) {
    & $Exe @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Exe $($Arguments -join ' ') exited with $LASTEXITCODE" }
}

# Fails on any clippy warning under codenotch/src/dc. Upstream files keep their own
# warnings: blocking on them would hold every change hostage to that cleanup.
function Test-DcClippy {
    # 2>&1 on a native command: 5.1 wraps stderr lines as errors, so Stop would abort on the
    # first warning. Read them as plain text instead.
    $ErrorActionPreference = 'Continue'
    $out = & cargo clippy --all-targets --locked --message-format=short 2>&1 | ForEach-Object { "$_" }
    $code = $LASTEXITCODE
    # Exit code first: a build that fails prints no warnings and would otherwise pass
    if ($code -ne 0) {
        $out | Where-Object { $_ -ne 'System.Management.Automation.RemoteException' } | Write-Host
        throw "cargo clippy exited with $code"
    }
    $dc = @($out | Select-String -Pattern 'src[\\/]dc[\\/]')
    $all = @($out | Select-String -Pattern ': warning: ').Count
    Write-Host "clippy: $all warning(s) in the crate, $($dc.Count) under src/dc"
    if ($dc.Count -gt 0) {
        $dc | ForEach-Object { Write-Host $_.Line -ForegroundColor Yellow }
        throw 'clippy warnings under src/dc'
    }
}

# The repository is public: no real host alias, IP, own domain or user name in any tracked file
# (AGENTS.md section 3). The words live in .git/info/private-words, which git never commits and
# every worktree of this clone shares; without that file the check is skipped.
function Test-PrivateWords {
    $common = (& git rev-parse --git-common-dir).Trim()
    $list = Join-Path $common 'info/private-words'
    if (-not (Test-Path $list)) { Write-Host 'no .git/info/private-words here: skipped'; return }
    $hits = @(& git grep -n -I -i -F -f $list -- ':/' 2>$null)
    # git grep: 0 = found, 1 = nothing found, more = it failed
    if ($LASTEXITCODE -gt 1) { throw "git grep exited with $LASTEXITCODE" }
    if ($hits.Count) {
        $hits | ForEach-Object { Write-Host $_ -ForegroundColor Yellow }
        throw 'private names in tracked files: write placeholders instead (AGENTS.md section 3)'
    }
    Write-Host 'no private names in tracked files'
    $global:LASTEXITCODE = 0
}

try {
    Invoke-Gate 'No private names' { Test-PrivateWords }
    Invoke-Gate 'UI pages parse' { Invoke-Native node @('scripts/check-ui-scripts.mjs') }

    # Upstream's Node tests, in windows.yml order
    Invoke-Gate 'Update controls' { Invoke-Native node @('scripts/test-update-ui.cjs') }
    Invoke-Gate 'Light surface theme' { Invoke-Native node @('--test', 'test-light-surface.cjs') }
    Invoke-Gate 'Carried notch spring and border' { Invoke-Native node @('--test', 'test-carry.cjs') }
    Invoke-Gate 'Claude sign-in controls' { Invoke-Native node @('scripts/test-claude-auth-ui.cjs') }
    Invoke-Gate 'Claude quota freshness' { Invoke-Native node @('scripts/test-claude-quota-freshness.cjs') }
    Invoke-Gate 'Account and taskbar controls' { Invoke-Native node @('--test', 'test-accounts-taskbar.cjs') }
    Invoke-Gate 'Korean card localization' { Invoke-Native node @('--test', 'scripts/test-ko-i18n.cjs') }
    Invoke-Gate 'Spanish card localization' { Invoke-Native node @('--test', 'scripts/test-es-i18n.cjs') }
    Invoke-Gate 'Notch percentage text' { Invoke-Native node @('scripts/test-notch-pct.cjs') }
    Invoke-Gate 'Usage pace deficit' { Invoke-Native node @('--test', 'test-deficit.cjs') }
    Invoke-Gate 'Qoder usage parsing' { Invoke-Native node @('test-qoder-usage.cjs') }
    Invoke-Gate 'Linux notch hover and contour' { Invoke-Native node @('--test', 'scripts/test-linux-notch.cjs') }

    # AgentIsland: logic tests (Claude), then the UI contract (UI & QA) once it exists
    Invoke-Gate 'AgentIsland logic' {
        Invoke-Native node @('--test', 'test-agentisland-island.cjs', 'test-agentisland-relay.cjs', 'test-agentisland-console.cjs', 'test-agentisland-t3panel.cjs', 'test-agentisland-vpsdock.cjs')
    }
    if (Test-Path 'test-agentisland-ui-contract.cjs') {
        Invoke-Gate 'AgentIsland UI contract' { Invoke-Native node @('--test', 'test-agentisland-ui-contract.cjs') }
    }

    Invoke-Gate 'Rebuild ui-dist' { Invoke-Native cargo @('run', '--locked', '-p', 'agentisland-rebrand') }
    Invoke-Gate 'Rust tests' { Invoke-Native cargo @('test', '--locked') }
    Invoke-Gate 'Codex headline selection' { Invoke-Native node @('--test', 'test-codex-headline.cjs') }
    Invoke-Gate 'Clippy (src/dc: 0 warnings)' { Test-DcClippy }

    Write-Host "`nverify: all $($results.Count) steps passed" -ForegroundColor Green
    $exit = 0
} catch {
    Write-Host "`nverify: FAILED - $($_.Exception.Message)" -ForegroundColor Red
    $exit = 1
} finally {
    $results | Format-Table -AutoSize | Out-String | Write-Host
    Pop-Location
}
exit $exit
