# SPDX-License-Identifier: MIT OR Apache-2.0
# Isolated synthetic metadata tests, never application dependencies.
$ErrorActionPreference = 'Stop'
$root = Join-Path ([IO.Path]::GetTempPath()) ('im-license-probe-' + [Guid]::NewGuid())
New-Item -ItemType Directory -Path $root | Out-Null
$policy = Join-Path $root 'deny.toml'
@'
[licenses]
allow = ["MIT", "Apache-2.0"]
exceptions = [{ name = "im-probe-dependency", version = "=0.1.0", allow = ["Zlib"] }]
'@ | Set-Content -Encoding ascii $policy
Push-Location $root
try {
    New-Item -ItemType Directory -Force src,dep/src | Out-Null
    @'
[package]
name = "im-probe-root"
version = "0.1.0"
edition = "2024"
license = "MIT"
[dependencies]
im-probe-dependency = { path = "dep" }
'@ | Set-Content -Encoding ascii Cargo.toml
    'fn main() {}' | Set-Content -Encoding ascii src/main.rs
    'pub fn fixture() {}' | Set-Content -Encoding ascii dep/src/lib.rs
    foreach ($case in @(
        @{version='0.1.0';license='Zlib';pass=$true},
        @{version='0.1.1';license='Zlib';pass=$false},
        @{version='0.1.0';license='GPL-3.0-only';pass=$false}
    )) {
        @"
[package]
name = "im-probe-dependency"
version = "$($case.version)"
edition = "2024"
license = "$($case.license)"
"@ | Set-Content -Encoding ascii dep/Cargo.toml
        & cargo generate-lockfile --offline
        if ($LASTEXITCODE -ne 0) { throw 'Probe lock generation failed' }
        # The positive case establishes valid config/CLI before negative cases.
        $previousPreference = $ErrorActionPreference
        try {
            $ErrorActionPreference = 'Continue'
            $output = & cargo deny --locked --offline --target x86_64-pc-windows-msvc check --config $policy licenses 2>&1
            $code = $LASTEXITCODE
        } finally {
            $ErrorActionPreference = $previousPreference
        }
        $output | Out-Host
        $output | Set-Content -Encoding utf8 "probe-$($case.version)-$($case.license).txt"
        if (($code -eq 0) -ne $case.pass) { throw "Unexpected license result: $($case.license) $($case.version) exit=$code" }
        if (!$case.pass -and (($output -join "`n") -notmatch 'license.*(rejected|not allowed|not accepted)|rejected.*license')) { throw 'Negative case did not report license rejection' }
    }
    Write-Host 'LICENSE POLICY PROBES PASSED'
} finally {
    Pop-Location
    Write-Host "Probe evidence retained at $root"
}
