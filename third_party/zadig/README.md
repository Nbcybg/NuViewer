# Bundled Zadig

`zadig.exe` (Zadig 2.9, from https://zadig.akeo.ie/ — digitally signed "Akeo Consulting"),
used by NuImporter's **Install WinUSB driver** button so users can put a camera on the
WinUSB driver that libusb-based capture (libgphoto2) needs on Windows, without hunting
for tools. The setup and the portable package install it next to nuimporter.exe; the
button launches it elevated (Windows UAC prompt), falling back to a signature-verified
download cached in `%LOCALAPPDATA%\NuViewer\tools\` if the bundled copy is missing.
`NUIMPORTER_ZADIG` overrides the path.

Replacing a camera's driver with WinUSB stops the camera maker's own software (and
Explorer card browsing) from seeing that camera until the driver is rolled back
(Device Manager → device → Driver → Roll Back Driver). See
`docs/third-party/zadig-NOTICE.txt`. Source: https://github.com/pbatard/libwdi (GPL v3).

## Provenance

Zadig 2.9 (2024-06-13), https://github.com/pbatard/libwdi/releases/download/v1.5.1/zadig-2.9.exe
SHA-256 and signature verified at vendoring time (2026-12-14): Authenticode signer
"Akeo Consulting", status Valid. To refresh: download the current zadig.exe from
zadig.akeo.ie, verify the signature reads "Akeo Consulting", and replace the file here.
