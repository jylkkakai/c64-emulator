# Downloads the third-party CPU test suites into test-data/ (not tracked by Git).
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
Write-Host 'Test data ready.'
