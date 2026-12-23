# Universe + Games icon

Render the source SVG from the repository root with librsvg and ImageMagick:

```sh
rsvg-convert assets/icon.svg -o assets/icon.png
magick assets/icon.png -define icon:auto-resize=256,128,64,48,32,24,16 assets/icon.ico
magick assets/icon.png -resize 302x302 -gravity center -background none -extent 432x432 android/res/drawable-nodpi/ic_foreground.png
```

# Logo

`logo.svg` is the emblem of `icon.svg` beside the name as outlines, so no font is needed to render it:

```sh
rsvg-convert assets/logo.svg -h 192 -o assets/logo.png
```

The letters are from the [Orbitron](https://github.com/theleagueof/orbitron) typeface,
Copyright 2018 The Orbitron Project Authors, with Reserved Font Name "Orbitron",
under the [SIL Open Font License 1.1](OFL-1.1.txt).

# Font fallback

`unifont-16.0.04.otf.zlib` contains the unmodified
[GNU Unifont 16.0.04 OpenType font](https://unifoundry.com/pub/unifont/unifont-16.0.04/font-builds/unifont-16.0.04.otf)
compressed with zlib. Distributed under the [SIL Open Font License 1.1](OFL-1.1.txt).

Copyright © 1998-2025 Roman Czyborra, Paul Hardy, Qianqian Fang, Andrew Miller,
Johnnie Weaver, David Corbett, Nils Moskopp, Rebecca Bettencourt, Ho-Seok Ee, et al.
