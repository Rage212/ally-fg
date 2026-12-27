param(
    [string]$CurrentVersion = '0.0.0',
    [int]$AppPid = 0,
    [long]$WindowHandle = 0,
    [switch]$Manual,
    [switch]$SelfTest
)
$ErrorActionPreference = 'Stop'
$repo = 'Rage212/ally-fg'

function Select-NextUpdate($releases, [version]$current) {
    $choices = foreach ($release in $releases) {
        if ($release.draft -or -not $release.prerelease -or $release.tag_name -notmatch '^next-v(\d+\.\d+\.\d+)$') { continue }
        $v = [version]$Matches[1]
        if ($v -le $current) { continue }
        $name = "Ally-FrameGen-Next-$v-Setup-x64.exe"
        $url = "https://github.com/$repo/releases/download/next-v$v/$name"
        $asset = @($release.assets | Where-Object {
            $_.name -ceq $name -and $_.state -eq 'uploaded' -and $_.browser_download_url -ceq $url -and
            $_.digest -match '^sha256:[a-fA-F0-9]{64}$' -and $_.size -gt 0 -and $_.size -lt 200MB
        })
        if ($asset.Count -ne 1) { continue }
        [pscustomobject]@{Version=$v; Url=$url; Name=$name; Hash=$asset[0].digest.Substring(7); Size=[long]$asset[0].size}
    }
    $choices | Sort-Object Version -Descending | Select-Object -First 1
}
function Verify-NextInstaller($path, $candidate) {
    if ((Get-Item -LiteralPath $path).Length -ne $candidate.Size) { throw 'Installer size mismatch.' }
    if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $candidate.Hash) { throw 'Installer SHA-256 mismatch.' }
}
if ($SelfTest) {
    function Fixture($v, $url, $digest, $draft=$false, $prerelease=$true) {
        $name = "Ally-FrameGen-Next-$v-Setup-x64.exe"
        if (-not $url) {$url = "https://github.com/$repo/releases/download/next-v$v/$name"}
        [pscustomobject]@{tag_name="next-v$v";draft=$draft;prerelease=$prerelease;assets=@([pscustomobject]@{name=$name;state='uploaded';browser_download_url=$url;digest=$digest;size=3})}
    }
    $hash = 'sha256:' + ('a'*64)
    $fixtures = @((Fixture '0.5.4' '' $hash), (Fixture '0.5.10' '' $hash), (Fixture '9.0.0' 'https://example.com/evil.exe' $hash), (Fixture '10.0.0' '' 'bad'), (Fixture '11.0.0' '' $hash $true), (Fixture '12.0.0' '' $hash $false $false))
    $best = Select-NextUpdate $fixtures ([version]'0.5.3')
    if ($best.Version -ne [version]'0.5.10') { throw 'Version selection or URL/digest filtering failed' }
    if (Select-NextUpdate $fixtures ([version]'0.5.10')) { throw 'Downgrade or invalid release selected' }
    $tmp = [IO.Path]::GetTempFileName()
    try {
        [IO.File]::WriteAllBytes($tmp, [byte[]](1,2,3))
        Verify-NextInstaller $tmp ([pscustomobject]@{Size=3;Hash=(Get-FileHash $tmp).Hash})
        $failed = $false
        try { Verify-NextInstaller $tmp ([pscustomobject]@{Size=3;Hash=('a'*64)}) } catch { $failed = $true }
        if (-not $failed) { throw 'Corrupt installer accepted' }
    } finally { Remove-Item -LiteralPath $tmp -Force }
    Write-Host 'Updater self-test passed: version sorting, draft and URL filtering, no downgrade, and hash verification.'
    exit 0
}

Add-Type -AssemblyName System.Windows.Forms
function Notice([string]$message) {
    [void][System.Windows.Forms.MessageBox]::Show($message,'Ally FrameGen Next updates','OK','Information')
}
$mutex = New-Object System.Threading.Mutex($false,'Local\AllyFGNext_Updater')
$held = $false
$downloadDir = $null
$installApproved = $false
try {
    try { $held = $mutex.WaitOne(0) } catch [System.Threading.AbandonedMutexException] { $held = $true }
    if (-not $held) { if ($Manual) { Notice 'An update check is already running.' }; exit 0 }
    # HTTPS only, with the normal Windows certificate chain. No GitHub token is required.
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    $headers = @{Accept='application/vnd.github+json';'X-GitHub-Api-Version'='2022-11-28'}
    $releases = Invoke-RestMethod -Uri "https://api.github.com/repos/$repo/releases?per_page=100" -Headers $headers -UserAgent 'AllyFrameGenNext-Updater' -TimeoutSec 20
    $candidate = Select-NextUpdate $releases ([version]$CurrentVersion)
    if (-not $candidate) { if ($Manual) { Notice "You're up to date ($CurrentVersion). No newer verified experimental release was found." }; exit 0 }
    $answer = [System.Windows.Forms.MessageBox]::Show("Ally FrameGen Next $($candidate.Version) is available (installed: $CurrentVersion). Download and install the experimental update now? Frame generation will stop and the app will restart. Your settings will be kept. The installer is unsigned.",'Ally FrameGen Next updates','YesNo','Question')
    if ($answer -ne [System.Windows.Forms.DialogResult]::Yes) { exit 0 }
    $installApproved = $true
    $downloadDir = Join-Path $env:TEMP ('AllyFGNextUpdate-' + [guid]::NewGuid())
    New-Item -ItemType Directory -Path $downloadDir | Out-Null
    $download = Join-Path $downloadDir $candidate.Name
    Invoke-WebRequest -Uri $candidate.Url -OutFile $download -UseBasicParsing -TimeoutSec 120
    Verify-NextInstaller $download $candidate
    $exe = Join-Path $PSScriptRoot 'ally_fg.exe'
    $app = Get-Process -Id $AppPid -ErrorAction SilentlyContinue
    if ($app) {
        if (-not $app.Path -or -not [string]::Equals($app.Path,$exe,[StringComparison]::OrdinalIgnoreCase)) { throw 'Application identity changed; please run the update again.' }
        Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class AllyUpdateWindow {
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
  [DllImport("user32.dll", SetLastError=true)] public static extern bool PostMessage(IntPtr hwnd, uint message, IntPtr w, IntPtr l);
}
'@
        [uint32]$owner = 0
        [void][AllyUpdateWindow]::GetWindowThreadProcessId([IntPtr]$WindowHandle,[ref]$owner)
        if ($owner -ne $AppPid) { throw 'Update window identity changed; please run the update again.' }
        if (-not [AllyUpdateWindow]::PostMessage([IntPtr]$WindowHandle,0x8002,[IntPtr]::Zero,[IntPtr]::Zero)) { throw 'Unable to request application exit.' }
        if (-not $app.WaitForExit(30000)) { throw 'The application did not close. Quit it normally and try again.' }
    }
    $p = Start-Process -FilePath $download -ArgumentList '/SILENT /NORESTART /SP-' -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "Setup did not complete (exit $($p.ExitCode)). Reopen the current app or run Setup manually." }
    if (Test-Path $exe -PathType Leaf) { Start-Process -FilePath $exe -ArgumentList '--start-hidden' -WorkingDirectory $PSScriptRoot }
} catch {
    if ($Manual -or $installApproved) { Notice "Update could not complete: $($_.Exception.Message)" }
} finally {
    if ($downloadDir) { Remove-Item -LiteralPath $downloadDir -Force -Recurse -ErrorAction SilentlyContinue }
    if ($held) { $mutex.ReleaseMutex() }
    $mutex.Dispose()
}
