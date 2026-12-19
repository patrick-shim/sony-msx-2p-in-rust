# MSX wordmark

`MSX-Logo.svg` is the original MSX wordmark from
[Wikimedia Commons](https://commons.wikimedia.org/wiki/File:MSX-Logo.svg).
The file page records the original Inkscape upload by Micha L. Rieser and
classifies the geometric text logo as public domain (`PD-textlogo`).

`msx-logo.png` is Wikimedia's 330-pixel raster rendering of that SVG, downloaded
from its published thumbnail URL. The desktop embeds it for its hardware
wordmark; it requires no runtime network access.

`msx-studio.svg` is the application's square icon artwork: the original MSX
wordmark retains its shape on independently drawn charcoal casework with a red
hardware accent. `msx-studio-256.png` is its window-icon export; `msx-studio.ico`
contains separately rendered 16/24/32/48/64/128/256-pixel native icon frames.
The installer uses the same icon and original vector hardware artwork from
`packaging/windows/assets/sidebar.svg`. These are maintained compile/package
assets. `tools/export-branding.mjs` reproduces them with the pinned external
resvg renderer; Node/resvg are not required to compile or run the emulator.

The MSX and Sony names identify the emulated hardware. This project is an
independent emulator, with no claim of endorsement by the hardware makers.

`Sony-logo.svg` and `sony-logo.png` are the original Sony white wordmark and
Wikimedia's 330-pixel raster version from
[Sony logo (white)](https://commons.wikimedia.org/wiki/File:Sony_logo_(white).svg).
That file credits Sony/sony.com and is classified as public domain geometric
text (`PD-textlogo`). The embedded wordmark avoids substituting a similar font.

Hardware layout reference:
[Sony HB-F1XV photographs and control descriptions](https://www.msx.org/wiki/Sony_HB-F1XV).
