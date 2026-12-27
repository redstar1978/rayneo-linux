# Protokoll

Quelle: statische Analyse der Windows-Software „LEINIAO / RayNeo Mirror Studio“ 1.5.5 (nicht ausgeführt),
https://file-ffalcon-xr.api-cn.leiniao.com/ffalcon_windows/ffalcon_windows_v1.5.5-release.zip
SHA-256 1cdae066549632ee98302afe48be55e9a2b8669d71f1623713eab6452f68c851
Die Software ist von 2024 und nennt die NXTWEAR S, nicht die Air 4 Pro. Abgeglichen mit
github.com/Gabarsolon/rayneo-air-control (Air 4 Pro) und github.com/wheaney/RayNeo-Air-3S-Pro-OpenVR.

HID-Report: 65 Byte = Report-ID, `0x66`, Befehl, Wert, Nullen. Das Original nutzt teils Report-ID 1, wir 0.
Antwort: 64 Byte, `0x99`, Typ (`0xC8` Antwort/Meldung, `0x65` Sensor), Länge (2), Zeit (4), Befehl, Daten.

| Befehl | Bedeutung | Fundstelle im Original |
|---|---|---|
| 0x00 | Zustand | XRSDK.dll GetDeviceInfo, 0x1800059c0 |
| 0x01 / 0x02 | Lagesensor an/aus | SetSensorOutputOn, 0x180006050 |
| 0x03 | Gyro kalibrieren | CalibGyro, 0x180005910 |
| 0x06 / 0x07 | 3D / 2D | GameAssembly 0x18024d467 / 0x18024d417 -> SetScreenResolution |
| 0x09 | Helligkeit (Tabelle 1,2,0,5,6,7,3,8 bei 0x180024070) | SetPanelLuminance, 0x180005e80 |
| 0x38 | Näherungssensor | SetPsensorOn, 0x180005f30 |
| 0x20 / 0x21 | 60 / 120 Hz | nicht im Original, aus den Projekten oben |
| 0x50 | Lautstärke 0-12 | nicht im Original, aus den Projekten oben |
| **0x66** | **Bootloader – nie senden** | nicht im Original, aus den Projekten oben |

Zustand: [21] Board, [24..36] Firmware-Datum, [40] Hz, [43] 3D an.
Sensor: float32 LE ab [4] Beschleunigung xyz, ab [16] Drehrate xyz (Grad/s).
