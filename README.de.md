# RayNeo unter Linux

[English](README.md)

Linux-Software für die Videobrille **RayNeo Air 4 Pro**: virtuelle Monitore im Raum, 3D-Filme und
Spiele, alles über ein Menü. Geschrieben in Rust, mit Kommandozeile und MCP-Schnittstelle für KI-Assistenten.

> Inoffizielles Projekt, keine Verbindung zu RayNeo/TCL. Benutzung auf eigene Gefahr.
>
> *Unofficial Linux app for the RayNeo Air 4 Pro glasses: head-tracked virtual monitors (GNOME/Wayland),
> one-click 3D video, Steam launcher, experimental SteamVR driver, CLI and MCP server. The interface is in German.*

| Monitore | 3D-Film | Spiel |
|---|---|---|
| ![Menü Monitore](bilder/menue-monitore.png) | ![Menü 3D-Film](bilder/menue-film.png) | ![Menü Spiel](bilder/menue-spiel.png) |

## Was es kann

### Monitore im Raum

![Drei Bildschirme stehen fest im Raum](bilder/raum.svg)

Ein bis fünf zusätzliche Bildschirme stehen fest vor dir. Du drehst den Kopf und schaust auf den nächsten.
Im Menü wählst du die Anzahl und den Bildschirm für Startleiste und Startmenü (Mitte, links, rechts oder Laptop).
Unten rechts auf jedem virtuellen Bildschirm liegen die Knöpfe „Mitte“ und „Menü“.

Beim Aufsetzen wird die Blickrichtung nach zwei Sekunden automatisch zur Mitte. Den Nullpunktfehler des
Lagesensors gleicht die App laufend aus, damit die Bildschirme nicht wegwandern.

Die Brille misst nur Drehungen. Vorbeugen oder zur Seite rücken ändert das Bild nicht.

### 3D-Filme

![Der Film wird auf beide Augen aufgeteilt](bilder/film.svg)

1. Film auf dem Laptop starten, zum Beispiel ein „3D SBS“-Video im Browser oder in VLC.
2. Im Menü **3D-Film → Laptop-Bild in 3D zeigen** anklicken.
3. Den Film auf Vollbild stellen.

Der Film muss die beiden Halbbilder schon enthalten, normale 2D-Filme werden nicht umgerechnet.
Sieht das Bild doppelt oder verzerrt aus, wechselt **Strg+Super+F** das Format.
Gespeicherte Filme spielt die App auch in voller Auflösung ab: über das Menü oder im Dateimanager
mit Rechtsklick → Skripte → **In 3D auf der Brille ansehen**. Kopiergeschützte Filme können schwarz bleiben.

### Spiele

Das Menü listet die installierten Steam-Spiele auf. Drei Ansichten stehen zur Wahl:

| Ansicht | Was passiert |
|---|---|
| Normal | Brille und Laptop zeigen dasselbe Bild. Das kostet keine zusätzliche Leistung. |
| 3D | Für Spiele, die selbst Nebeneinander-3D ausgeben. Der Laptop zeigt das Bild mit. |
| VR (Versuch) | Startet SteamVR mit dem mitgelieferten Treiber. |

**Kopfsteuerung:** In der Ansicht „3D“ bewegt dein Kopf die Maus. Das geht in allen Spielen, in denen man sich mit
der Maus umsieht, solange das Spiel im Vollbild vorn liegt und die Brille aufgesetzt ist. Dreht sich der Blick zu
schnell oder zu langsam, stellst du das im Menü mit „Kopf +“ und „Kopf −“ ein. Eine passende kostenlose Demo ist
[3D Side by Side Prototype](https://colourlesspony.itch.io/3d-side-by-side-protoype) (Format „Nebeneinander, voll“).

## Tastenkürzel

Sie gelten nur, solange etwas auf der Brille läuft.

| Tasten | Wirkung |
|---|---|
| Strg+Super+M | Blickrichtung zur neuen Mitte machen |
| Strg+Super+F | Bildschirme mitführen; im Film: Format wechseln |
| Strg+Super+K | im 3D-Spiel: Kopfsteuerung an/aus |
| Strg+Super+Q | Beenden, alles wird zurückgestellt |

## Installieren

Voraussetzungen: GNOME auf Wayland, [Rust](https://rustup.rs) und diese Pakete (Ubuntu, Zorin):

```sh
sudo apt install g++ ffmpeg x11-xserver-utils zenity gstreamer1.0-pipewire gstreamer1.0-plugins-base
```

Zugriff auf die Brille ohne root, danach die Brille neu anstecken:

```sh
sudo cp assets/70-rayneo.rules /etc/udev/rules.d/ && sudo udevadm control --reload
```

Bauen und installieren (nur ins eigene Benutzerverzeichnis):

```sh
./install.sh
```

Danach steht **RayNeo Brille** im Startmenü und auf dem Schreibtisch.

## Kommandozeile

```sh
rayneo                  # Menü
rayneo raum 3           # drei Bildschirme im Raum
rayneo film             # Laptop-Bild in 3D auf die Brille
rayneo play film.mkv    # Filmdatei in 3D
rayneo ende             # alles beenden
rayneo help             # alle Befehle
```

## MCP

Damit kann ein KI-Assistent die Brille bedienen („Starte drei Bildschirme, Leiste links“):

```sh
claude mcp add --scope user rayneo -- ~/.local/bin/rayneo mcp
```

## Was getestet ist

Getestet auf einem Gerät: ThinkPad mit Intel-Grafik, Zorin OS mit GNOME 46, RayNeo Air 4 Pro.

| Funktion | Stand |
|---|---|
| Monitore im Raum | läuft, mit drei Bildschirmen bis 120 Bilder/s |
| 3D-Film vom Laptop | läuft, 24 und 30 Bilder/s ohne Verlust |
| 3D-Spiel | Demo mit Kopfsteuerung läuft; GNOME begrenzt die Aufnahme bei 60 Bildern/s auf etwa 36 |
| VR | **noch nie mit echtem SteamVR gelaufen**, nur gegen eine nachgebaute Gegenstelle (`steamvr/probe.cpp`) |
| Andere Brillen und Desktops | nicht getestet |

## Aufbau

| Datei | Aufgabe |
|---|---|
| `src/device.rs` | USB-Befehle, Einzelheiten in [PROTOKOLL.md](PROTOKOLL.md) |
| `src/fusion.rs` | Kopflage aus dem Lagesensor |
| `src/mutter.rs`, `src/capture.rs` | virtuelle Bildschirme anlegen und aufnehmen |
| `src/space.rs` | Sitzungen (Raum, Film, Spiel, VR) und OpenGL-Ausgabe |
| `src/headmouse.rs` | Kopfbewegung als Maus |
| `src/gui.rs`, `src/button.rs` | Menü und schwebende Knöpfe |
| `src/steam.rs`, `steamvr/` | Steam-Spiele und SteamVR-Treiber |
| `src/mcp.rs` | MCP-Server |

`cargo test --release` läuft ohne Brille und braucht ffmpeg. Bei Problemen hilft `$XDG_RUNTIME_DIR/rayneo-raum.log`.

Der Befehl `0x66` startet den Bootloader der Brille und ist im Programm absichtlich nicht vorhanden.

## Dank und Lizenz

MIT, siehe [LICENSE](LICENSE). Achsen und Einheiten des Lagesensors stammen aus
[FireBlaze236/rayneo-linux](https://github.com/FireBlaze236/rayneo-linux) (MIT, [Lizenztext](LICENSE-rayneo-linux)).
Protokollwissen auch aus [rayneo-air-control](https://github.com/Gabarsolon/rayneo-air-control) und
[RayNeo-Air-3S-Pro-OpenVR](https://github.com/wheaney/RayNeo-Air-3S-Pro-OpenVR).
`steamvr/openvr_driver.h` ist von Valve ([BSD-Lizenz](steamvr/LICENSE-openvr)).
