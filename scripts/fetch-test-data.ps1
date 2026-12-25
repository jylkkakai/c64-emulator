# Downloads the third-party test suites into test-data/ (not tracked by Git).
# The unpacked SingleStepTests files take about 1.2 GB. Safe to run again.
$ErrorActionPreference = 'Stop'
$root = Join-Path (Split-Path $PSScriptRoot -Parent) 'test-data'
New-Item -ItemType Directory -Force $root | Out-Null

function Invoke-Git {
    git @args
    if ($LASTEXITCODE -ne 0) { throw "git $args failed" }
}

# Pinned commits, so that the tests don't change underneath us.
function Get-Suite($name, $url, $commit, $folder) {
    $dir = Join-Path $root $name
    if (-not (Test-Path $dir)) {
        Invoke-Git clone --quiet --no-checkout --depth 1 --filter=blob:none --sparse $url $dir
    }
    Invoke-Git -C $dir sparse-checkout set $folder
    Invoke-Git -C $dir fetch --quiet --depth 1 --filter=blob:none origin $commit
    Invoke-Git -C $dir -c advice.detachedHead=false checkout --quiet $commit
}

Get-Suite 'dormann' 'https://github.com/Klaus2m5/6502_65C02_functional_tests.git' '7954e2dbb49c469ea286070bf46cdd71aeb29e4b' 'bin_files'
Get-Suite 'singlestep' 'https://github.com/SingleStepTests/65x02.git' '2f6980a2d95757486c7bee24355c360e40e2a224' '6502/v1'
# Wolfgang Lorenz's suite, as maintained by the VICE project, at a pinned revision.
$lorenz = Join-Path $root 'lorenz'
$url = 'https://svn.code.sf.net/p/vice-emu/code/!svn/bc/46553/testprogs/general/Lorenz-2.15/src/'
New-Item -ItemType Directory -Force $lorenz | Out-Null
$names = (Invoke-WebRequest -UseBasicParsing $url).Links.href |
    Where-Object { $_ -like '*.prg' -and $_ -notmatch 'dtv|plus4|128' }
if ($names.Count -lt 280) { throw "expected about 290 programs at $url, found $($names.Count)" }
$config = foreach ($name in $names) {
    if (-not (Test-Path (Join-Path $lorenz $name))) { "url = $url$name"; "output = $name" }
}
if ($config) {
    Push-Location $lorenz
    try {
        $config | curl.exe --silent --show-error --fail --remove-on-error --parallel --parallel-max 6 --config -
        if ($LASTEXITCODE -ne 0) { throw 'downloading the Lorenz suite failed; run this script again' }
    } finally { Pop-Location }
}

Write-Host 'Test data ready.'
