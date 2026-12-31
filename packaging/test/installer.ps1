# Installs an older version, uses it, installs the new one over it, and removes it. For a throw-away computer. usage: installer.ps1 <older setup.exe> <setup.exe>
param($Old, $New)
$ErrorActionPreference = 'Stop'; $script:Bad = 0; $env:TMDB_API = 'http://127.0.0.1:9'
function Is($Name, $Good) { if ($Good) { "ok   $Name" } else { "FAIL $Name"; $script:Bad++ } }
function Setup($File, $More = @()) { $p = Start-Process -Wait -PassThru $File (@('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER', "/LOG=$PWD\setup.log") + $More); if ($p.ExitCode) { Get-Content setup.log | Select-Object -Last 40 }; $p.ExitCode }
function Check($Step) { python -I "$PSScriptRoot/check.py" "$App\Crabaret Server.exe" $Data $Films $Step | Out-Host; Is "check $Step" ($LASTEXITCODE -eq 0) }
$App = "$env:LOCALAPPDATA\Programs\Crabaret Server"; $Data = "$env:LOCALAPPDATA\Crabaret Server"; $Films = "$env:USERPROFILE\Test films"; $Menu = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs"
Is 'installs the older version' ((Setup $Old @('/TASKS=atsignin')) -eq 0)
Is 'a leftover file of the old web app' (Test-Path "$App\program\web\old.chunk.js"); Is 'start menu' ((Test-Path "$Menu\Crabaret Server.lnk") -and (Test-Path "$Menu\Stop Crabaret Server.lnk")); Is 'starts at sign-in' (Test-Path "$Menu\Startup\Crabaret Server.lnk")
Check 'first'
# The update comes while it runs
Start-Process "$App\Crabaret Server.exe" '--quiet'; Start-Sleep 4; Is 'runs before the update' (@(Get-Process 'media-server' -ErrorAction Ignore).Count -eq 1)
Is 'installs over it' ((Setup $New) -eq 0); Is 'stopped it for that' (@(Get-Process 'media-server' -ErrorAction Ignore).Count -eq 0); Is 'the old web app is gone' (-not (Test-Path "$App\program\web\old.chunk.js"))
$v = (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*' | Where-Object DisplayName -Like 'Crabaret Server*'); "installed: $($v.DisplayVersion)"; Is 'listed once' (@($v).Count -eq 1)
# The new installer brought FFmpeg beside the media server
& "$env:ProgramFiles\Git\bin\bash.exe" ("$PSScriptRoot/../ffmpeg.sh".Replace('\', '/')) check windows x86_64 "$App\program\crabaret-ffmpeg.exe" "$App\licences\ffmpeg" | Out-Host; Is 'brings FFmpeg and its licences' ($LASTEXITCODE -eq 0)
Check 'again'
Start-Process "$App\Crabaret Server.exe" '--quiet'; Start-Sleep 4
$p = Start-Process -Wait -PassThru "$App\unins000.exe" '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'; for ($i = 0; $i -lt 30 -and (Test-Path $App); $i++) { Start-Sleep 1 }
Is 'removes it while it runs' ($p.ExitCode -eq 0 -and -not (Test-Path $App) -and @(Get-Process 'media-server', 'Crabaret Server' -ErrorAction Ignore).Count -eq 0)
Is 'no menu entries left' (-not (Test-Path "$Menu\Crabaret Server.lnk") -and -not (Test-Path "$Menu\Startup\Crabaret Server.lnk")); Is 'keeps the settings' (Test-Path "$Data\server.db"); Is 'leaves the films' (@(Get-ChildItem -Recurse -File $Films).Count -ge 4)
"$script:Bad wrong"; exit $script:Bad
