# Builds the Windows programs, the portable .zip and the installer. usage: build.ps1 -Web <web app from web-files.sh> -Out <folder> [-Iscc <ISCC.exe>]
# Needs Rust, the Visual Studio build tools and Git for Windows, whose bash runs packaging/ffmpeg.sh. FFmpeg comes from its
# release, or from the folder FFMPEG_DIR.
param([Parameter(Mandatory)] $Web, [Parameter(Mandatory)] $Out, $Iscc)
$ErrorActionPreference = 'Stop'; $PSNativeCommandUseErrorActionPreference = $true
$Root = (Resolve-Path "$PSScriptRoot/../..").Path.Replace('\', '/'); $Web = (Resolve-Path $Web).Path; New-Item -ItemType Directory -Force $Out | Out-Null; $Out = (Resolve-Path $Out).Path; Set-Location $Root
$Version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"').Matches[0].Groups[1].Value
$T = "$Root/target/windows"; Remove-Item -Recurse -Force $T -ErrorAction Ignore; New-Item -ItemType Directory $T, "$T/res" | Out-Null

# Name, version, icon
$rc = (Get-ChildItem 'C:/Program Files (x86)/Windows Kits/10/bin/*/x64/rc.exe' | Sort-Object FullName | Select-Object -Last 1).FullName
foreach ($p in @(@('media-server', 'Crabaret Server (media server)', 'media-server.exe'), @('crabaret-desktop', 'Crabaret Server', 'Crabaret Server.exe'))) {
    (Get-Content -Raw packaging/windows/app.rc).Replace('@ROOT@', $Root).Replace('@NUMBERS@', $Version.Replace('.', ',') + ',0').Replace('@VERSION@', $Version).Replace('@TITLE@', $p[1]).Replace('@FILE@', $p[2]) | Set-Content -Encoding utf8 "$T/res/$($p[0]).rc"
    & $rc /nologo /fo "$T/res/$($p[0]).res" "$T/res/$($p[0]).rc"
}
# The C library goes into the programs, so that nothing else has to be installed
$env:CRABARET_RES = (Resolve-Path "$T/res").Path; $env:RUSTFLAGS = '-C target-feature=+crt-static'
cargo build --release --locked --workspace --target x86_64-pc-windows-msvc
$Bin = "$Root/target/x86_64-pc-windows-msvc/release"

$App = "$T/Crabaret Server"; New-Item -ItemType Directory "$App/program", "$App/licences" | Out-Null
Copy-Item "$Bin/crabaret-server.exe" "$App/Crabaret Server.exe"; Copy-Item "$Bin/media-server.exe" "$App/program/"; Copy-Item -Recurse $Web "$App/program/web"
Copy-Item LICENSE "$App/licences/LICENSE.txt"; Copy-Item LICENSE-GPL-3 "$App/licences/LICENSE-GPL-3.txt"; python -I packaging/licences.py x86_64-pc-windows-msvc "$App/licences/THIRD-PARTY.txt"
# FFmpeg beside the media server, with its licences. By its full path: a plain "bash" can be the one of WSL
& "$env:ProgramFiles/Git/bin/bash.exe" packaging/ffmpeg.sh windows x86_64 "$App/program/crabaret-ffmpeg.exe" "$App/licences/ffmpeg"
if ($Iscc) { & $Iscc /Qp "/DVersion=$Version" "/DApp=$App" "/DOut=$Out" packaging/windows/installer.iss }

# The portable one is the same with three more files
Copy-Item packaging/windows/portable.txt, 'packaging/windows/Stop Crabaret Server.cmd' $App
(Get-Content -Raw 'packaging/windows/Read me.txt').Replace('@VERSION@', $Version) | Set-Content -Encoding utf8 "$App/Read me.txt"
$zip = "$Out/crabaret-server-$Version-windows-x64.zip"; Remove-Item $zip -ErrorAction Ignore
Compress-Archive -Path $App -DestinationPath $zip -CompressionLevel Optimal
Get-ChildItem $Out, $App, "$App/program" -File | Format-Table Name, Length
