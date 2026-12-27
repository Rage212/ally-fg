$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)

$version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version = "([^"]+)"').Groups[1].Value
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw 'Invalid package version' }
$runtimeUrl = 'https://github.com/sdil87/ally-fg/releases/download/runtime-v1/Ally-FrameGen-Runtime-XDNA2-v1-win-x64.zip'
$runtimeSha256 = '4590C00B10FF3AC5E0B2EBA525FE490A03F6226FC02483586EAEC00B91CB9189'
$stage = Join-Path $PWD 'installer-stage'
$dist = Join-Path $PWD 'installer-dist'
$tempRoot = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { $env:TEMP }
$runtimeZip = Join-Path $tempRoot ('ally-fg-runtime-' + [guid]::NewGuid() + '.zip')
if (Test-Path $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
if (Test-Path $dist) { Remove-Item -LiteralPath $dist -Recurse -Force }
New-Item -ItemType Directory $stage,$dist | Out-Null
try {
    Invoke-WebRequest -Uri $runtimeUrl -OutFile $runtimeZip
    $actual = (Get-FileHash $runtimeZip -Algorithm SHA256).Hash
    if ($actual -ne $runtimeSha256) { throw "Upstream runtime checksum mismatch: $actual" }
    Expand-Archive -LiteralPath $runtimeZip -DestinationPath $stage
} finally { Remove-Item -LiteralPath $runtimeZip -Force -ErrorAction SilentlyContinue }

$required = @('onnxruntime.dll','rife_encode_384x224_ctx.onnx','rife_block0_384x224_ctx.onnx')
foreach ($file in $required) {
    if (-not (Test-Path -LiteralPath (Join-Path $stage $file) -PathType Leaf)) { throw "Runtime missing $file" }
}
Copy-Item target/release/ally_fg.exe,LICENSE,THIRD_PARTY_NOTICES.md,README.md,DEVELOPMENT.md,assets/FONT-LICENSE.txt,updater/update-next.ps1 -Destination $stage -Force

$iscc = (Get-Command ISCC.exe -ErrorAction SilentlyContinue | Select-Object -First 1).Source
if (-not $iscc) { $iscc = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe' }
if (-not (Test-Path $iscc)) { throw 'Install Inno Setup 6 (ISCC.exe) before building.' }
& $iscc "/DAppVersion=$version" 'installer/AllyFrameGenNext.iss'
if ($LASTEXITCODE -ne 0) { throw "Inno Setup compile failed: $LASTEXITCODE" }

$setup = Join-Path $dist "Ally-FrameGen-Next-$version-Setup-x64.exe"
if (-not (Test-Path $setup -PathType Leaf)) { throw 'Setup executable was not produced' }
$hash = (Get-FileHash $setup -Algorithm SHA256).Hash
"$hash  $(Split-Path $setup -Leaf)" | Out-File -Encoding ascii (Join-Path $dist 'SHA256SUMS.txt')

# Smoke test on a disposable Windows CI runner only. Never launch or require NPU hardware.
if ($env:GITHUB_ACTIONS -eq 'true') {
    $testRoot = Join-Path $env:RUNNER_TEMP ('ally-fg-install-test-' + [guid]::NewGuid())
    $setupArgs = "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /DIR=`"$testRoot`""
    function Install-Smoke {
        $p = Start-Process -FilePath $setup -ArgumentList $setupArgs -Wait -PassThru
        if ($p.ExitCode -ne 0) { throw "Setup exit code $($p.ExitCode)" }
        foreach ($file in @('ally_fg.exe','update-next.ps1') + $required) {
            $installed = Join-Path $testRoot $file
            if (-not (Test-Path $installed -PathType Leaf)) { throw "Installed file missing: $file" }
            if ((Get-FileHash $installed).Hash -ne (Get-FileHash (Join-Path $stage $file)).Hash) { throw "Installed file changed: $file" }
        }
    }
    Install-Smoke
    $config = Join-Path $testRoot 'next.cfg'
    'prediction=1' | Set-Content $config
    Install-Smoke
    if ((Get-Content $config -Raw).Trim() -ne 'prediction=1') { throw 'Upgrade failed to preserve settings' }
    $uninstaller = Get-ChildItem -Path $testRoot -Filter 'unins*.exe' | Select-Object -First 1
    if (-not $uninstaller) { throw 'Uninstaller missing' }
    $runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    if (-not (Test-Path $runKey)) { New-Item -Path $runKey -Force | Out-Null }
    New-ItemProperty -Path $runKey -Name 'Ally_FG_Next' -Value 'ci-smoke-test' -PropertyType String -Force | Out-Null
    $p = Start-Process -FilePath $uninstaller.FullName -ArgumentList '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "Uninstall exit code $($p.ExitCode)" }
    if (Test-Path (Join-Path $testRoot 'ally_fg.exe')) { throw 'Uninstall failed to remove application' }
    if (Get-ItemProperty -Path $runKey -Name 'Ally_FG_Next' -ErrorAction SilentlyContinue) { throw 'Uninstall left startup entry' }
    if (-not (Test-Path $config)) { throw 'Uninstall did not preserve settings' }
    Write-Host 'Installer smoke test passed: install, upgrade, uninstall, runtime hashes, settings and startup cleanup.'
}
