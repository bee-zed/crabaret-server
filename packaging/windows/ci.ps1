# The steps of the build on GitHub, for Windows. See packaging/ci.sh. usage: ci.ps1 <web.tgz> <folder for the files> <folder for pictures>
# Changes the computer it runs on.
param($Web, $Out, $Pictures)
$ErrorActionPreference = 'Stop'; $PSNativeCommandUseErrorActionPreference = $true; Set-Location "$PSScriptRoot/../.."; $env:TMDB_API = 'http://127.0.0.1:9'
$Tools = @{}; Get-Content packaging/tools.env | Where-Object { $_ -match '^(\w+)=(.*)$' } | ForEach-Object { $Tools[$Matches[1]] = $Matches[2] }
rustup toolchain install $Tools.RUST --profile minimal; rustup default $Tools.RUST
$env:RUSTFLAGS = '-C target-feature=+crt-static'; cargo test --locked --workspace --target x86_64-pc-windows-msvc
$Work = "$env:TEMP\crabaret-ci"; New-Item -ItemType Directory -Force $Work, $Out, $Pictures | Out-Null; tar -xzf $Web -C $Work
Invoke-WebRequest $Tools.INNO_URL -OutFile $Work/inno.exe; if ((Get-FileHash $Work/inno.exe).Hash -ne $Tools.INNO_SHA) { throw 'Inno Setup has another checksum' }
Start-Process -Wait $Work/inno.exe '/VERYSILENT', '/SUPPRESSMSGBOXES', '/CURRENTUSER', '/NORESTART', "/DIR=$Work\inno"; $Iscc = "$Work\inno\ISCC.exe"
./packaging/windows/build.ps1 -Web $Work/web -Out $Out -Iscc $Iscc
# An older version for the update test: the same programs, with a file that the new one no longer has
Remove-Item -Recurse -Force older -ErrorAction Ignore; Copy-Item -Recurse target/windows older; Set-Content "older/Crabaret Server/program/web/old.chunk.js" 'old'
& $Iscc /Qp /DVersion=0.1.9 "/DApp=$PWD\older\Crabaret Server" "/DOut=$PWD\older" packaging/windows/installer.iss

$PSNativeCommandUseErrorActionPreference = $false; $script:Bad = 0
# Goes on after a failure, so that one run shows all of them
function Try-It($Name, [scriptblock] $Do) { "== $Name"; $global:LASTEXITCODE = 0; try { & $Do | Out-Host; if ($LASTEXITCODE) { throw "code $LASTEXITCODE" } } catch { "FAILED: $Name, $_"; $script:Bad++ } }
$zip = (Get-ChildItem $Out/*-windows-x64.zip).FullName; $setup = (Get-ChildItem $Out/*-windows-x64-setup.exe).FullName; $a = "$HOME/My programs ü/Crabaret Server"
Try-It 'needs no other files' {
    $d = (Get-ChildItem 'C:\Program Files*\Microsoft Visual Studio\*\*\VC\Tools\MSVC\*\bin\Hostx64\x64\dumpbin.exe' | Select-Object -Last 1).FullName
    foreach ($f in 'Crabaret Server.exe', 'program/media-server.exe') { $n = & $d /nologo /dependents "target/windows/Crabaret Server/$f" | Select-String '\.dll'; "$f`: $($n -join ' ')"; if (-not $n -or $n -match 'vcruntime|msvcp|api-ms-win-crt|ucrtbase') { throw 'needs the C library' } }
}
Try-It 'portable' {
    Expand-Archive $zip "$HOME/My programs ü"
    & "$env:ProgramFiles/Git/bin/bash.exe" packaging/ffmpeg.sh check windows x86_64 "$a/program/crabaret-ffmpeg.exe" "$a/licences/ffmpeg"; if ($LASTEXITCODE) { throw 'FFmpeg' }
    python -I packaging/test/check.py "$a/Crabaret Server.exe" "$a/data" "$HOME/Portable films"; if ($LASTEXITCODE) { throw 'check.py' }
    if (Test-Path "$env:LOCALAPPDATA/Crabaret Server") { throw 'it wrote outside its folder' }; (Get-Item "$a/Crabaret Server.exe").VersionInfo | Format-List ProductName, FileVersion; & "$a/program/media-server.exe" --version
}
Try-It 'icon near the clock' { ./packaging/test/icon.ps1 $a $Pictures }
Try-It 'installer' { ./packaging/test/installer.ps1 (Get-ChildItem older/*setup.exe).FullName $setup }
exit $script:Bad
