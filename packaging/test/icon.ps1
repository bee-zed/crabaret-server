# What a person sees on Windows: starts it as a double-click does, takes pictures, and looks at the messages. usage: icon.ps1 <program folder> <folder for pictures>
param($App, $Out)
$ErrorActionPreference = 'Stop'; New-Item -ItemType Directory -Force $Out | Out-Null; $Out = (Resolve-Path $Out).Path; Add-Type -AssemblyName System.Windows.Forms, System.Drawing; $script:Bad = 0; $exe = "$App/Crabaret Server.exe"
Add-Type -Namespace W -Name U -MemberDefinition '[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern System.IntPtr FindWindowW(string c, string t); [DllImport("user32.dll")] public static extern bool PostMessageW(System.IntPtr h, uint m, System.IntPtr w, System.IntPtr l); [DllImport("user32.dll")] public static extern System.IntPtr SendMessageW(System.IntPtr h, uint m, System.IntPtr w, System.IntPtr l);'
function Is($Name, $Good) { if ($Good) { "ok   $Name" } else { "FAIL $Name"; $script:Bad++ } }
function Picture($Name) { $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $i = New-Object Drawing.Bitmap $b.Width, $b.Height; $g = [Drawing.Graphics]::FromImage($i); try { $g.CopyFromScreen(0, 0, 0, 0, $i.Size); $i.Save("$Out/$Name.png") } catch { "no picture: $_" } }
function Window { [W.U]::FindWindowW('CrabaretServerIcon', [NullString]::Value) }
$p = Start-Process -PassThru $exe; Start-Sleep 6; Is 'runs, with its hidden window' ((Window) -ne [IntPtr]::Zero -and -not $p.HasExited); Is 'no console window' (-not (Get-Process media-server).MainWindowHandle.ToInt64()); Picture 'started'
$s = Start-Process -PassThru $exe; Is 'a second double-click ends by itself' ($s.WaitForExit(8000)); Is 'one server' (@(Get-Process media-server).Count -eq 1)
[W.U]::PostMessageW((Window), 0x8001, 0, 0x0205) | Out-Null; Start-Sleep 2; Picture 'menu'
[W.U]::PostMessageW((Window), 0x001F, 0, 0) | Out-Null; [W.U]::PostMessageW((Window), 0x0111, 2, 0) | Out-Null; Start-Sleep 4; Is 'the menu shows the log' (Get-Process | Where-Object MainWindowTitle -Like 'server*Notepad'); Picture 'log'; Get-Process notepad -ErrorAction Ignore | Stop-Process -Force
# "Stop the server" in the menu
[W.U]::PostMessageW((Window), 0x001F, 0, 0) | Out-Null; [W.U]::PostMessageW((Window), 0x0111, 3, 0) | Out-Null; Is 'the menu stops it' ($p.WaitForExit(15000) -and $p.ExitCode -eq 0 -and -not (Get-Process media-server -ErrorAction Ignore))
# Signing out of Windows
$p = Start-Process -PassThru $exe '--quiet'; Start-Sleep 4; $h = Window; $r = [W.U]::SendMessageW($h, 0x0011, 0, 0); [W.U]::SendMessageW($h, 0x0016, 1, 0) | Out-Null; Is 'ends cleanly when Windows does' ($r -eq 1 -and -not (Get-Process media-server -ErrorAction Ignore) -and (Get-Content "$App/data/server.log" | Select-Object -Last 1) -match 'asked to stop'); $p.WaitForExit(5000) | Out-Null
# Killed from outside: the server must not stay behind
$p = Start-Process -PassThru $exe '--quiet'; Start-Sleep 4; $p.Kill(); Start-Sleep 3; Is 'the server ends with it' (-not (Get-Process media-server -ErrorAction Ignore))
# Its port is taken after the first start
$port = (Get-Content -Raw "$App/data/config.json" | ConvertFrom-Json).port; $l = [Net.Sockets.TcpListener]::new([Net.IPAddress]::IPv6Any, $port); $l.Server.DualMode = $true; $l.Start()
$p = Start-Process -PassThru $exe; Start-Sleep 5; $h = [W.U]::FindWindowW('#32770', 'Crabaret Server'); Is 'says that the port is taken' ($h -ne [IntPtr]::Zero); Picture 'port'; [W.U]::PostMessageW($h, 0x0010, 0, 0) | Out-Null; Is 'and ends' ($p.WaitForExit(8000)); $l.Stop()
$p = Start-Process -PassThru $exe '--quiet'; Start-Sleep 4; cmd /c "`"$App\Stop Crabaret Server.cmd`""; Is 'the stop file works' ($p.WaitForExit(10000))
Get-Process 'Crabaret Server', 'media-server' -ErrorAction Ignore | Stop-Process -Force
Get-Process msedge, iexplore -ErrorAction Ignore | Stop-Process -Force; exit $script:Bad
