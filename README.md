# RayNeo Air 4 Pro on Linux: virtual monitors, 3D movies, games

**Unofficial Linux app for the RayNeo Air 4 Pro AR glasses.** Head-tracked virtual monitors (3DoF) on GNOME/Wayland, one-click SBS 3D video, a Steam launcher, a command line and an MCP server for AI assistants. Written in Rust. The interface is in German.

[Deutsche Anleitung](README.de.md)

> Not affiliated with RayNeo or TCL. Use at your own risk.

| Monitors | 3D movie | Games |
|---|---|---|
| ![Monitor menu](bilder/menue-monitore.png) | ![3D movie menu](bilder/menue-film.png) | ![Games menu](bilder/menue-spiel.png) |

## Features

- **Virtual monitors:** one to five extra screens that stay fixed in space while you turn your head. Sensor drift is corrected continuously. The glasses only measure rotation, so leaning does not change the picture.
- **3D movies:** shows side-by-side 3D video from the browser, VLC or a file in real 3D. Normal 2D films are not converted.
- **Games:** starts your Steam games mirrored, in side-by-side 3D with head movement as the mouse, or through an experimental SteamVR driver.
- **MCP server:** lets an AI assistant control the glasses ("open three screens").

![Three screens fixed in space](bilder/raum.svg)

## What has been tested

One setup: ThinkPad with Intel graphics, Zorin OS with GNOME 46, RayNeo Air 4 Pro.

| Feature | Status |
|---|---|
| Virtual monitors | works, three screens at up to 120 fps |
| 3D movie from the laptop | works, 24 and 30 fps without dropped frames |
| 3D games | demo with head control works; GNOME limits capture to about 36 fps at 60 Hz |
| VR | **never run with real SteamVR**, only against a simulated counterpart |
| Other glasses and desktops | not tested. Reports are welcome as an issue |

## Install

You need GNOME on Wayland, [Rust](https://rustup.rs) and these packages (Ubuntu, Zorin):

```sh
sudo apt install g++ ffmpeg x11-xserver-utils zenity gstreamer1.0-pipewire gstreamer1.0-plugins-base
git clone https://github.com/redstar1978/rayneo-linux.git && cd rayneo-linux
sudo cp assets/70-rayneo.rules /etc/udev/rules.d/ && sudo udevadm control --reload
./install.sh
```

Reconnect the glasses afterwards. **RayNeo Brille** then appears in the start menu.

## Command line

```sh
rayneo                  # menu
rayneo raum 3           # three screens in space
rayneo film             # laptop picture in 3D on the glasses
rayneo play film.mkv    # play a video file in 3D
rayneo ende             # stop everything
claude mcp add --scope user rayneo -- ~/.local/bin/rayneo mcp   # MCP server
```

| Keys (while something runs on the glasses) | Effect |
|---|---|
| Ctrl+Super+M | re-center the view |
| Ctrl+Super+F | screens follow your head; in a movie: change the format |
| Ctrl+Super+K | in a 3D game: head control on/off |
| Ctrl+Super+Q | quit and restore everything |

The USB protocol is documented in [PROTOKOLL.md](PROTOKOLL.md) (German).

## Credits and license

MIT, see [LICENSE](LICENSE). Sensor axes and units come from [FireBlaze236/rayneo-linux](https://github.com/FireBlaze236/rayneo-linux) (MIT, [license text](LICENSE-rayneo-linux)). Protocol knowledge also from [rayneo-air-control](https://github.com/Gabarsolon/rayneo-air-control) and [RayNeo-Air-3S-Pro-OpenVR](https://github.com/wheaney/RayNeo-Air-3S-Pro-OpenVR). `steamvr/openvr_driver.h` is by Valve ([BSD license](steamvr/LICENSE-openvr)).
