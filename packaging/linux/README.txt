Crabaret Server @VERSION@

Start:   double-click crabaret-server, or run ./crabaret-server in a terminal.
         Your browser opens. The first time you create your user there.
Stop:    the button in its window, or Ctrl+C in the terminal, or ./crabaret-server --stop

No screen on this computer? Create the first user, then start it:
         ./crabaret-server --add-user anna
         ./crabaret-server
Then open http://<address of this computer>:16192 on another device.

Settings and users are kept in ~/.local/share/crabaret. Your films are never changed.
Remove it: stop it, then delete this folder, and ~/.local/share/crabaret if you want to forget the settings too.

Crabaret is a separate project, not made or endorsed by the Jellyfin team.
Licences are in the folder "licences".
