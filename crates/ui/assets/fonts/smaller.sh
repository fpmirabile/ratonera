#!/bin/sh
# Makes the two fonts here from those of https://github.com/notofonts/latin-greek-cyrillic (version
# 2.015), which are 1.2 MB: needs fonttools. The OFL allows it, and Noto Sans has no reserved name.
#
# Without the instructions for the pixels of old screens, which our renderer does not run, and only
# with the letters of European languages. For all others the system has a font.
set -eu
from=${1:?the folder with the original fonts}
cd "$(dirname "$0")"
for font in NotoSans-Regular NotoSans-Bold; do
    pyftsubset "$from/$font.ttf" --output-file="$font.ttf" --no-hinting --notdef-outline \
        --layout-features=kern,ccmp,locl --name-IDs='*' \
        --unicodes='U+20-7E,U+A0-17F,U+218-21B,U+386-3CE,U+400-45F,U+490-491,U+2010-2026,U+2030-203A,U+20AC,U+2116,U+2122,U+2190-2193,U+2212' \
        --drop-tables+=hdmx,VDMX,DSIG,gasp,LTSH,PCLT
done
