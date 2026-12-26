# Downloads the third-party test suites into test-data/ (not tracked by Git).
# The unpacked SingleStepTests files take about 1.2 GB. Safe to run again.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$project = Split-Path $PSScriptRoot -Parent
$root = Join-Path $project 'test-data'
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

# Downloads files (paths relative to $url) that $dir doesn't have yet.
function Get-Files($url, $dir, $files) {
    New-Item -ItemType Directory -Force $dir | Out-Null
    $config = foreach ($file in $files) {
        if (-not (Test-Path (Join-Path $dir $file))) { "url = $url/$file"; "output = $file" }
    }
    if (-not $config) { return }
    Push-Location $dir
    try {
        $config | curl.exe --silent --show-error --fail --remove-on-error --create-dirs --parallel --parallel-max 6 --config -
        if ($LASTEXITCODE -ne 0) { throw "downloading from $url failed; run this script again" }
    } finally { Pop-Location }
}

Get-Suite 'dormann' 'https://github.com/Klaus2m5/6502_65C02_functional_tests.git' '7954e2dbb49c469ea286070bf46cdd71aeb29e4b' 'bin_files'
Get-Suite 'singlestep' 'https://github.com/SingleStepTests/65x02.git' '2f6980a2d95757486c7bee24355c360e40e2a224' '6502/v1'

# The VICE project's test programs, at a pinned revision.
$vice = 'https://svn.code.sf.net/p/vice-emu/code/!svn/bc/46553/testprogs'

# Wolfgang Lorenz's suite.
$url = "$vice/general/Lorenz-2.15/src"
$names = (Invoke-WebRequest -UseBasicParsing "$url/").Links.href |
    Where-Object { $_ -like '*.prg' -and $_ -notmatch 'dtv|plus4|128' }
if ($names.Count -lt 280) { throw "expected about 290 programs at $url, found $($names.Count)" }
Get-Files $url (Join-Path $root 'lorenz') $names

# Chip and cartridge tests, with reference pictures for those that need one.
foreach ($source in 'VICII', 'SID', 'drive', 'CIA', 'CPU', 'interrupts', 'C64/carts') {
    $name = (Split-Path $source -Leaf).ToLower()
    $files = foreach ($line in Get-Content (Join-Path $project "crates\c64-core\tests\vice-$name.txt")) {
        if ($line -notlike '#*') {
            $folder, $program, $kind, $null, $extra = $line -split ','
            "$folder/$program"
            if ($kind -eq 'screenshot') { "$folder/references/$program.png" }
            if ($kind -like 'screenshot-*') {
                "$folder/references/$program$($kind.Substring('screenshot'.Length)).png"
            }
            if ($extra -and $extra -like '*.*') { "$folder/$extra" }
        }
    }
    Get-Files "$vice/$source" (Join-Path $root $name) ($files | Select-Object -Unique)
}

Write-Host 'Test data ready.'
