# SPDX-License-Identifier: MIT OR Apache-2.0
param(
    [ValidateSet('headless','client','both')][string]$Profile = 'both',
    [ValidateRange(1,32)][int]$Jobs = 2,
    [switch]$Fetch,
    [switch]$NegativeProbe
)
$ErrorActionPreference = 'Stop'
function Invoke-Checked([string]$Program, [string[]]$Arguments) {
    Write-Host "$Program $($Arguments -join ' ')"
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program failed with exit code $LASTEXITCODE" }
}
Push-Location (Join-Path $PSScriptRoot '..')
try {
    if ($NegativeProbe) {
        Invoke-Checked git @('rev-parse','--verify','refs/heads/im-deliberately-absent-verification-probe')
        throw 'Negative probe unexpectedly resolved a ref'
    }
    $target = 'x86_64-pc-windows-msvc'
    $lock = (Get-FileHash Cargo.lock -Algorithm SHA256).Hash
    Invoke-Checked git @('rev-parse','HEAD')
    Invoke-Checked rustc @('-vV')
    Invoke-Checked cargo @('-V')
    if ($Fetch) { Invoke-Checked cargo @('fetch','--locked','--target',$target) }
    Invoke-Checked cargo @('fmt','--all','--','--check')
    $profiles = if ($Profile -eq 'both') { @('headless','client') } else { @($Profile) }
    foreach ($p in $profiles) {
        $flags = @('--locked','--offline','--target',$target,'--no-default-features','--jobs',"$Jobs")
        if ($p -eq 'client') { $flags += @('--features','client') }
        Invoke-Checked cargo (@('clippy') + $flags + @('--all-targets','--','-D','warnings'))
        Invoke-Checked cargo (@('build') + $flags)
        Invoke-Checked cargo (@('test') + $flags)
    }
    if ((Get-FileHash Cargo.lock -Algorithm SHA256).Hash -ne $lock) { throw 'Cargo.lock changed' }
    Invoke-Checked git @('diff','--exit-code','HEAD','--','Cargo.lock')
    Write-Host 'ALL VERIFICATION GATES PASSED'
} finally { Pop-Location }
