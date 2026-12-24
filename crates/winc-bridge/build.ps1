param([string]$Mobile, [switch]$Offline)
$ErrorActionPreference = 'Stop'
$root = Resolve-Path "$PSScriptRoot/../.."
$settings = @{
    _LINK_ = '/DEBUG:NONE /INCREMENTAL:NO'
    RAYON_NUM_THREADS = '1'
    RUST_MIN_STACK = '16777216'
    CARGO_PROFILE_DEV_DEBUG = '0'
    CARGO_PROFILE_TEST_DEBUG = '0'
    CARGO_TARGET_DIR = "$root/target"
}
if ($Offline) { $settings.CARGO_NET_OFFLINE = 'true' }
if ($Mobile) { $Mobile = (Resolve-Path $Mobile).Path }
$previous = @{}
function Invoke-BridgeCargo([string[]]$Arguments) {
    & cargo @Arguments --locked -j 1
    if ($LASTEXITCODE) { throw "cargo $Arguments failed" }
}
Push-Location $root
try {
    foreach ($key in $settings.Keys) {
        $previous[$key] = [Environment]::GetEnvironmentVariable($key)
        [Environment]::SetEnvironmentVariable($key, $settings[$key])
    }
    Invoke-BridgeCargo @('test','-p','winc-bridge','--all-targets','-p','winc-protocol','-p','winc-acp')
    Invoke-BridgeCargo @('test','-p','winc-preview','--lib','mobile_preview_bounds')
    Invoke-BridgeCargo @('test','-p','winc-app','--lib','--config','profile.test.package.winc-app.incremental=false','mobile::repository')
    if ($Mobile) {
        foreach ($file in @('src/lib.rs','v1.jsonl')) {
            $server = (Get-Content -Raw -Encoding UTF8 "crates/winc-protocol/$file").Replace("`r`n","`n")
            $client = (Get-Content -Raw -Encoding UTF8 "$Mobile/crates/winc-protocol/$file").Replace("`r`n","`n")
            if ($server -cne $client) { throw "Protocol mismatch in $file" }
        }
        & "$PSScriptRoot/test-mobile.ps1" -Mobile $Mobile -Panel
    }
    Invoke-BridgeCargo @('build','-p','winc','--config','profile.dev.package.winc-app.incremental=false')
    Get-FileHash "$root/target/debug/winc.exe"
} finally {
    foreach ($key in $previous.Keys) {
        [Environment]::SetEnvironmentVariable($key, $previous[$key])
    }
    Pop-Location
}
