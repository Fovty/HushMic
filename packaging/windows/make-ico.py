#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
# Copyright (c) 2026 hushmic

"""The program's icon for Windows, from the app icon's PNG files.

usage: make-ico.py [--check]

Writes crates/hushmic/res/hushmic.ico from
packaging/tray/hicolor/<size>/apps/hushmic.png (packaging/tray/make-icons.py
draws those; run this one after it). `--check` writes nothing and fails when
the committed icon is not what the PNG files give.

An .ico holds one image per size, 256 px at most. The two large ones stay
PNG files, the others are stored as plain pixels: every program reads those.
"""
import pathlib
import struct
import sys
import zlib

ROOT = pathlib.Path(__file__).resolve().parents[2]
PNGS = ROOT / "packaging" / "tray" / "hicolor"
ICO = ROOT / "crates" / "hushmic" / "res" / "hushmic.ico"
SIZES = [16, 22, 24, 32, 48, 64, 128, 256]
AS_PNG = 128


def pixels(png):
    """The rows of a PNG file, top to bottom, 4 bytes RGBA a pixel."""
    at, data = 8, b""
    while at < len(png):
        length, kind = struct.unpack(">I4s", png[at:at + 8])
        body = png[at + 8:at + 8 + length]
        if kind == b"IHDR":
            width, height, *form = struct.unpack(">2I5B", body)
            if form != [8, 6, 0, 0, 0]:
                raise SystemExit("not an RGBA PNG file with 8 bits a colour")
        elif kind == b"IDAT":
            data += body
        at += 12 + length
    data, stride = zlib.decompress(data), 4 * width
    rows, above = [], bytes(stride)
    for y in range(height):
        start = y * (stride + 1)
        how, row = data[start], bytearray(data[start + 1:start + 1 + stride])
        for i in range(stride):
            left = row[i - 4] if i >= 4 else 0
            up, corner = above[i], above[i - 4] if i >= 4 else 0
            if how == 1:
                add = left
            elif how == 2:
                add = up
            elif how == 3:
                add = (left + up) // 2
            elif how == 4:
                guess = left + up - corner
                add = min((left, up, corner), key=lambda v: abs(guess - v))
            else:
                add = 0
            row[i] = (row[i] + add) & 255
        rows.append(bytes(row))
        above = rows[-1]
    return rows


def bitmap(png, size):
    """The image as an icon holds it without PNG: a header, the pixels bottom
    to top as BGRA, and a mask of one bit a pixel for what cannot blend."""
    colours, mask = b"", b""
    for row in reversed(pixels(png)):
        bits = 0
        for x in range(size):
            r, g, b, a = row[4 * x:4 * x + 4]
            colours += bytes((b, g, r, a))
            bits = bits << 1 | (a == 0)
        width = (size + 31) // 32 * 32
        mask += (bits << width - size).to_bytes(width // 8, "big")
    head = struct.pack("<3I2H6I", 40, size, 2 * size, 1, 32, 0, len(colours) + len(mask), 0, 0, 0, 0)
    return head + colours + mask


def icon():
    head, images = struct.pack("<3H", 0, 1, len(SIZES)), b""
    for size in SIZES:
        png = (PNGS / f"{size}x{size}" / "apps" / "hushmic.png").read_bytes()
        image = png if size >= AS_PNG else bitmap(png, size)
        at = 6 + 16 * len(SIZES) + len(images)
        head += struct.pack("<4B2H2I", size % 256, size % 256, 0, 0, 1, 32, len(image), at)
        images += image
    return head + images


def main():
    ico, name = icon(), ICO.relative_to(ROOT)
    if sys.argv[1:] == ["--check"]:
        if not ICO.is_file() or ICO.read_bytes() != ico:
            raise SystemExit(f"{name} is not what the PNG files give: run packaging/windows/make-ico.py")
        print(f"{name} matches the PNG files")
    elif sys.argv[1:]:
        raise SystemExit(__doc__)
    else:
        ICO.write_bytes(ico)
        print(f"wrote {name}: {len(ico)} bytes, {', '.join(map(str, SIZES))} px")


if __name__ == "__main__":
    main()
