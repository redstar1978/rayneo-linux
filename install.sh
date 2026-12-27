#!/bin/sh
# Baut und installiert ins Benutzerverzeichnis (kein root noetig)
set -e
cd "$(dirname "$0")"
bin="$HOME/.local/bin"
share="$HOME/.local/share"
cargo build --release
steamvr/bauen.sh "$share/rayneo/steamvr/rayneo" || echo "SteamVR-Treiber nicht gebaut (g++ fehlt?), alles andere geht trotzdem"
install -Dm755 target/release/rayneo "$bin/rayneo"
install -Dm644 assets/rayneo.svg "$share/icons/hicolor/scalable/apps/rayneo.svg"
fertig=$(mktemp -d)
trap 'rm -r "$fertig"' EXIT
for f in assets/*.desktop "assets/In 3D auf der Brille ansehen"; do
  sed "s#@BIN@#$bin#" "$f" > "$fertig/$(basename "$f")"
done
install -Dm644 -t "$share/applications" "$fertig"/*.desktop
install -Dm755 -t "$share/nautilus/scripts" "$fertig/In 3D auf der Brille ansehen"
D="$(xdg-user-dir DESKTOP)"
for f in rayneo rayneo-3d rayneo-raum; do
  install -m755 "$fertig/$f.desktop" "$D/$f.desktop"
  gio set "$D/$f.desktop" metadata::trusted true || true
done
update-desktop-database "$share/applications"
