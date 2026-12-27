#!/bin/sh
# Baut den SteamVR-Treiber in den angegebenen Ordner
set -e
cd "$(dirname "$0")"
ziel="${1:?Zielordner fehlt}"
mkdir -p "$ziel/bin/linux64"
cp treiber/driver.vrdrivermanifest "$ziel/"
g++ -std=c++17 -O2 -Wall -fPIC -shared -fvisibility=hidden -static-libstdc++ -static-libgcc \
  -o "$ziel/bin/linux64/driver_rayneo.so" driver.cpp -pthread
