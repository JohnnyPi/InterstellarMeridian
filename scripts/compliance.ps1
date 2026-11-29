# SPDX-License-Identifier: MIT OR Apache-2.0
param([ValidateSet('headless','client','both')][string]$Profile = 'both')
$ErrorActionPreference = 'Stop'
function Assert-Exit([string]$Label) {
    if ($LASTEXITCODE -ne 0) { throw "$Label failed with exit code $LASTEXITCODE" }
}
function Invoke-Checked([string]$Program, [string[]]$Arguments) {
    & $Program @Arguments
    Assert-Exit $Program
}
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $denyVersion = & cargo deny --version
    Assert-Exit 'cargo deny version'
    if ($denyVersion -ne 'cargo-deny 0.19.9') { throw "Unexpected cargo-deny: $denyVersion" }
    $aboutVersion = & cargo about --version
    Assert-Exit 'cargo about version'
    if ($aboutVersion -ne 'cargo-about 0.9.3') { throw "Unexpected cargo-about: $aboutVersion" }
    $target = 'x86_64-pc-windows-msvc'
    $lock = (Get-FileHash Cargo.lock -Algorithm SHA256).Hash
    $baseline = Import-Csv docs/implementation/IM_T4_Windows_Dependency_Baseline.csv
    $profiles = if ($Profile -eq 'both') { @('headless','client') } else { @($Profile) }
    foreach ($p in $profiles) {
        $dir = Join-Path 'target/compliance' $p
        New-Item -ItemType Directory -Force $dir | Out-Null
        $flags = @('--locked','--offline','--no-default-features')
        if ($p -eq 'client') { $flags += @('--features','client') }
        $json = & cargo metadata @flags --format-version 1 --filter-platform $target
        Assert-Exit "$p metadata"
        $json | Set-Content -Encoding utf8 (Join-Path $dir 'metadata.json')
        $meta = ($json -join "`n") | ConvertFrom-Json
        $tree = & cargo tree @flags --target $target --edges normal,build --prefix none --format '{p}'
        Assert-Exit "$p tree"
        $tree | Set-Content -Encoding utf8 (Join-Path $dir 'tree.txt')
        $keys = @{}
        foreach ($line in $tree) {
            if ($line -match '^([\w-]+) v([^\s]+)') {
                if ($Matches[1] -ne 'interstellar_meridian') { $keys["$($Matches[1])@$($Matches[2])"] = $true }
            } elseif ($line.Trim() -and $line.Trim() -notin @('[build-dependencies]','[dependencies]')) { throw "Unparsed tree line: $line" }
        }
        $actual = @(foreach ($key in ($keys.Keys | Sort-Object)) {
            $matchesFound = @($meta.packages | Where-Object { "$($_.name)@$($_.version)" -ceq $key })
            if ($matchesFound.Count -ne 1) { throw "Ambiguous or missing metadata: $key" }
            $m = $matchesFound[0]
            [pscustomobject]@{name=$m.name;version=$m.version;source=$m.source;license=$m.license}
        })
        $actual | Export-Csv -NoTypeInformation -Encoding utf8 (Join-Path $dir 'inventory.csv')
        $expected = @($baseline | Where-Object { $_.$p -eq 'true' } | Select-Object name,version,source,license)
        $diff = @(Compare-Object $expected $actual -Property name,version,source,license -CaseSensitive)
        if ($diff.Count) { $diff | Format-Table | Out-Host; throw "$p dependency inventory changed; review required" }
        $forbidden = @('bevy_audio','rodio','cpal')
        if ($p -eq 'headless') { $forbidden += @('bevy_render','bevy_pbr','wgpu','winit','bevy_winit') }
        foreach ($m in $actual) { if ($m.name -in $forbidden) { throw "Forbidden $p dependency $($m.name)" } }
        # The deny gate is authoritative for license policy; about is notice generation.
        Invoke-Checked cargo (@('deny') + $flags + @('--target',$target,'check','--exclude-dev','licenses'))
        Invoke-Checked cargo (@('about','generate') + $flags + @('--target',$target,'--fail','--format','json','--output-file',(Join-Path $dir 'notices.json')))
        Invoke-Checked cargo (@('about','generate') + $flags + @('--target',$target,'--fail','--output-file',(Join-Path $dir 'notices.html'),'about.hbs'))
        if ((Get-Item (Join-Path $dir 'notices.json')).Length -eq 0) { throw 'Empty notice output' }
        Write-Host "$p compliance checks passed ($($actual.Count) third-party packages); notices require manual review"
    }
    if ((Get-FileHash Cargo.lock -Algorithm SHA256).Hash -ne $lock) { throw 'Cargo.lock changed' }
} finally { Pop-Location }
