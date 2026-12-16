# Bundled libgphoto2 runtime

`gphoto2.exe` (the libgphoto2 command-line tool) plus its runtime DLLs, camera libraries
(`lib/libgphoto2/2.5.34/`) and IO libraries (`lib/libgphoto2_port/0.12.2/`), used by NuImporter
for brand-independent PTP camera capture (Nikon, Sony, Fujifilm, OM System and other PTP
cameras) when the built-in Canon EDSDK path does not apply. NuImporter looks for
`gphoto2\gphoto2.exe` next to itself and then sets `CAMLIBS`/`IOLIBS`/`PATH` for the child
process so the bundled set is used as-is (an installed darktable sets those variables
globally, which would otherwise shadow this build).

## Provenance

Built by MSYS2 from the official packages (2026-12-13):

- `mingw-w64-ucrt-x86_64-gphoto2` 2.5.32 (the CLI)
- `mingw-w64-ucrt-x86_64-libgphoto2` 2.5.34 (libraries and camlibs)
- dependencies: libusb, libexif, libxml2, libjpeg-turbo, libiconv, gettext-runtime,
  libltdl, readline, popt, termcap, zlib (see `licenses/`)

To refresh: install MSYS2, run
`pacman -S mingw-w64-ucrt-x86_64-gphoto2` in a UCRT64 shell, then copy
`ucrt64/bin/gphoto2.exe` and its DLL dependencies (check with `ldd`), the
`ucrt64/lib/libgphoto2/<version>/*.dll` and `ucrt64/lib/libgphoto2_port/<iolib-version>/*.dll`
runtime files and the corresponding `ucrt64/share/licenses/*` folders into this layout.
Keep the `lib/libgphoto2/<version>` folder name in sync with the DLLs copied.
The full camlib set is kept (about 2.1 MB) so older bodies keep working.

Licences: see `licenses/` (libgphoto2 and the gphoto2 CLI are GPL-2.0-or-later; most
supporting libraries are LGPL/BSD/MIT — each folder has its text) and
`docs/third-party/gphoto2-NOTICE.txt`. Sources: https://www.gphoto.org/proj/libgphoto2/
and the MSYS2 packages above.

## Windows USB note

On Windows, libusb can enumerate a camera through the normal driver stack but can only
*claim* the USB interface when a WinUSB driver is bound to it — the same limitation
darktable/digiKam users hit (they swap the camera's driver with Zadig, which then makes
the vendor software unusable for that camera until swapped back). Canon bodies do not
need this in NuImporter: they are captured through the Canon EDSDK path instead. For
other brands the gphoto2 path works where the camera's driver exposes a WinUSB
interface (some vendor drivers do), and otherwise needs the WinUSB swap.
