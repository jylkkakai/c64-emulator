# Downloads the MEGA65 project's Open ROMs (LGPL-3.0-or-later) into roms/open/.
# The emulator uses them when roms/ has no original ROMs.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$dir = Join-Path (Split-Path $PSScriptRoot -Parent) 'roms\open'
New-Item -ItemType Directory -Force $dir | Out-Null
$url = 'https://raw.githubusercontent.com/MEGA65/open-roms/ad178dbe4d48cd6a317737a8e0e7e662f7e33d32'
$files = @{
    'basic.bin'   = 'bin/basic_generic.rom'
    'kernal.bin'  = 'bin/kernal_generic.rom'
    'chargen.bin' = 'bin/chargen_openroms.rom'
    'LICENSE'     = 'LICENSE'
}
foreach ($name in $files.Keys) {
    Invoke-WebRequest -UseBasicParsing "$url/$($files[$name])" -OutFile (Join-Path $dir $name)
}
Write-Host "Open ROMs ready in $dir"
