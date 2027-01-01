# Crabaret Server on a computer

For Windows 10 or 11 (64-bit Intel or AMD) and for Linux (64-bit Intel, AMD or ARM, such as a Raspberry Pi with a 64-bit system). To run it from the source code instead, see `running.md`.

A server on a computer sends files as they are, so the picture of a film must be of a kind that the player knows. Converting the picture is done by the phone's video chip, through the phone app, or on a computer by an FFmpeg that has the x264 encoder (see `modules.md`). The converter that the packages bring has it from version 0.7.1.

The **converter** is a small FFmpeg of our own. It converts a film's **sound**, so that browsers can play Dolby and DTS films, and from version 0.7.1 it makes a film's **picture** smaller with x264, for players that cannot play the film as it is and for slow connections. From version 0.6.3 the Docker image and the Windows and Linux packages bring it: the file `crabaret-ffmpeg` beside the server's program, with its licences in a folder `ffmpeg` beside the other licences. Until 0.7.0 it was FFmpeg 8.1.4 under the LGPL; from 0.7.1 it is FFmpeg 8.1.4 with x264, under the GPL 2 or later. Nothing needs to be installed, and a newer FFmpeg comes with a new version of Crabaret. An FFmpeg named in `config.json` still goes first. From 0.5.4 to 0.6.2 an administrator adds it under Settings, Converting films. See the [user's page about it](https://github.com/bee-zed/crabaret/blob/main/docs/converter.md), and `modules.md` for how it works.

## Which file?

| You have | Take | |
| --- | --- | --- |
| Windows | `...-windows-x64-setup.exe` | Installs for you alone, without administrator rights |
| Windows, nothing to install | `...-windows-x64.zip` | Unpack and start. Everything stays in that folder, for example on a USB disk |
| Any Linux | `...AppImage` | One file. Make it executable, then double-click |
| Debian, Ubuntu, Mint, Raspberry Pi OS | `..._amd64.deb` or `..._arm64.deb` | In the list of apps, and can run as a service |
| Fedora, openSUSE and similar | `...x86_64.rpm` or `...aarch64.rpm` | The same |
| Any Linux, by hand | `...tar.gz` | Unpack and start |

`x86_64`, `amd64` and `x64` mean Intel and AMD. `aarch64` and `arm64` mean ARM. `SHA256SUMS` has a checksum for each file: `sha256sum -c SHA256SUMS --ignore-missing`.

## First start

Start it, and your browser opens. Create your user there, then add your folders under Settings, Libraries. Other devices at home open `http://<address of this computer>:16192`. A server that was set up with version 0.4.1 or older keeps its port, 8096.

Only the browser that the program itself opened can create the first user, not other devices and not other websites. If port 16192 is taken at the very first start, the next free one is used.

**Stopping it**
- Windows: right-click the blue icon near the clock (perhaps behind the small arrow), then "Stop the server". Or "Stop Crabaret Server" in the start menu, or in the folder of the portable version.
- Linux: it runs while its small window is open. Without a window (when the computer has neither `zenity` nor `kdialog`): right-click it in the list of apps, "Stop the server". In a terminal: Ctrl+C, or `crabaret-server --stop`.

Starting it a second time only opens the browser again.

## Windows will warn you

- **"Windows protected your PC" (SmartScreen).** The files are not signed: a certificate costs money every year. Windows warns about every unsigned program that few people have downloaded. "More info", then "Run anyway" starts it. If you want to be sure that the file is the right one, compare its checksum first: `Get-FileHash <file>` in PowerShell.
- **The firewall.** At the first start Windows may ask whether the program may use the network. Allow private networks. Without that only this computer can open the server. An account without administrator rights cannot allow it: ask somebody who has them.
- Some virus scanners distrust unsigned programs too.

## Where things are kept

| | Settings, users, posters |
| --- | --- |
| Windows, installed | `%LOCALAPPDATA%\Crabaret Server` |
| Windows, portable | the folder `data` beside the program |
| Linux | `~/.local/share/crabaret` |
| Linux, as a service | `/var/lib/crabaret-server` |

The log is `server.log` in the same folder (for the service: `journalctl -u crabaret-server`). To make a backup, stop the server and copy the folder. Your films are only read, never changed.

Your key for The Movie Database, if you enter one: on Linux it is in a file that only your user can read. On Windows it is encrypted with a key that Windows ties to your account (DPAPI), so after moving the portable folder to another computer you have to enter it again. Users and settings move along.

## As a service on Linux

The `.deb` and `.rpm` packages can run the server for the whole computer, also when nobody is signed in. They do not turn that on by themselves:

```
sudo crabaret-server --add-user anna
sudo systemctl enable --now crabaret-server
```

This is also the way for a computer without a screen. The service runs as its own user and reads only what everybody may read. `/usr/share/doc/crabaret-server/README` says how to let it read films in your home folder.

## Updating and removing

Settings, General says when there is a newer version, if the daily look is on. It is not installed by itself.

Install the newer version over the old one. The settings stay. For the portable version and the `.tar.gz`, stop the server and copy the new files over the old ones.

- Windows: Settings, Apps. You are asked whether to delete the settings too. "No" is the default.
- Linux: the settings stay. Delete the folder above if you want to forget them. `apt purge` deletes those of the service.

## For developers

`packaging/` has everything. GitHub builds and tests it (`.github/workflows/desktop.yml`), when started by hand or by pushing to the branch `desktop-ci`. It publishes nothing. The version is in `Cargo.toml`, the web app's commit and the tools with their checksums in `packaging/tools.env`.

The server itself (`server/`) knows nothing of windows and icons. What differs between systems is in `server/src/platform.rs`. `desktop/` is the small program that people start. It runs the server like any module (`docs/modules.md`): it starts it with `--restarts --stop-with-parent` and gives it `SET_UP_KEY` and, on Windows, `MODULE_SECRET`.

Not built yet, and what it would need:
- **Flatpak**: a manifest that builds from source without a network, or takes the finished program; the permission to use the network and to read chosen folders (`xdg-videos` at first, others through the file chooser, which the server does not use yet); an account at Flathub. A service that runs without a signed-in user is not possible.
- **Snap**: a `snapcraft.yaml`, the plugs `network-bind`, `home` and `removable-media` (the last one has to be connected by hand), and an account at the Snap Store. It could run as a service.
- **Windows on ARM**: such computers can run the Intel version, more slowly. Nobody has tried it.
- **32-bit computers and macOS**: not built.
