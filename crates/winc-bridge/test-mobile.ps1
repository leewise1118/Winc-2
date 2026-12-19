param([Parameter(Mandatory)][string]$Mobile, [switch]$Panel)
$ErrorActionPreference = 'Stop'
$previous = $env:WINC_MOBILE_TEST
$previousFixture = $env:WINC_PANEL_FIXTURE
$target = $env:CARGO_TARGET_DIR
$debug = $env:CARGO_PROFILE_TEST_DEBUG
$devDebug = $env:CARGO_PROFILE_DEV_DEBUG
$root = Resolve-Path "$PSScriptRoot/../.."
$manifest = Resolve-Path "$Mobile/Cargo.toml"
Push-Location $root
try {
    $env:CARGO_PROFILE_TEST_DEBUG = $null
    $env:CARGO_PROFILE_DEV_DEBUG = $null
    $env:CARGO_TARGET_DIR = Join-Path (Split-Path $manifest) 'target'
    $artifacts = cargo test --manifest-path $manifest --locked -j 1 -p winc-mobile --lib --no-run --message-format=json
    if ($LASTEXITCODE) { throw 'Mobile test compilation failed' }
    $exe = $artifacts | ForEach-Object { $_ | ConvertFrom-Json } | Where-Object {
        $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'winc_mobile' -and $_.executable
    } | Select-Object -ExpandProperty executable -Last 1
    if (!$exe) { throw 'Missing WincMobile test runner' }
    $env:WINC_MOBILE_TEST = $exe
    $env:CARGO_PROFILE_TEST_DEBUG = $debug
    $env:CARGO_PROFILE_DEV_DEBUG = $devDebug
    $env:CARGO_TARGET_DIR = "$root/target"
    cargo test --locked -j 1 -p winc-bridge --test mobile -- --interop
    if ($LASTEXITCODE) { throw 'Mobile interoperability test failed' }
    if ($Panel) {
        $compiled = cargo test --locked -j 1 -p winc-bridge --test mobile --no-run --message-format=json
        if ($LASTEXITCODE) { throw 'ACP fixture compilation failed' }
        $fixture = $compiled | ForEach-Object { $_ | ConvertFrom-Json } | Where-Object {
            $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'mobile' -and $_.executable
        } | Select-Object -ExpandProperty executable -Last 1
        if (!$fixture) { throw 'Missing bridge test executable' }
        $env:WINC_PANEL_FIXTURE = $fixture
        cargo test --locked -j 1 -p winc-app --lib --config profile.test.package.winc-app.incremental=false -- --ignored mobile::panel_draft_and_permission
        if ($LASTEXITCODE) { throw 'Desktop conversation fixture failed' }
    }
} finally {
    $env:WINC_PANEL_FIXTURE = $previousFixture
    $env:CARGO_PROFILE_TEST_DEBUG = $debug
    $env:CARGO_PROFILE_DEV_DEBUG = $devDebug
    $env:CARGO_TARGET_DIR = $target
    $env:WINC_MOBILE_TEST = $previous
    Pop-Location
}
