#!/usr/bin/env python3
"""Makes both shadows carts' textures, from ambientCG's originals.

Usage: carts/shadows/make-textures.py FOLDER

FOLDER holds these zips, as ambientCG (https://ambientcg.com/, CC0) names them: Carpet003_2K-PNG.zip,
Bricks059_2K-PNG.zip, WoodFloor043_2K-PNG.zip and Rubber001_2K-PNG.zip. It needs numpy, Pillow, ImageMagick 7 and the
`basisu` tool. The carts' `data/` folders hold what it makes, so it's only for changing them.

- `shadows/data/carpet_*.ktx2`: the carpet, 2048².
- `shadows_hybrid/data/materials_*.ktx2`: an array of all four at 1024², in the order of `LAYERS`.

All are UASTC with every mip level. The levels are made here rather than by `basisu`: colour is averaged in linear light,
since averaging its sRGB encoding would darken it level by level, and normals as vectors, then made unit length again.
A normal's X goes in red, green and blue and its Y in alpha, where Basis keeps two channels apart.
"""

import pathlib
import struct
import subprocess
import sys
import tempfile
import zipfile

import numpy as np
from PIL import Image

CARTS = pathlib.Path(__file__).resolve().parent.parent

# The array's layers, as `Layer` in shadows_hybrid lists them.
LAYERS = ["Carpet003", "Bricks059", "WoodFloor043", "Rubber001"]


def read(folder, name, kind, scratch):
    """Returns a map of the original, square, as numbers from 0 to 1."""
    source, eight_bit = scratch / "source.png", scratch / "8-bit.png"
    with zipfile.ZipFile(folder / f"{name}_2K-PNG.zip") as archive:
        source.write_bytes(archive.read(f"{name}_2K-PNG_{kind}.png"))
    # Pillow can't read 16-bit colour.
    subprocess.run(["magick", source, "-depth", "8", f"PNG24:{eight_bit}"], check=True)
    pixels = np.asarray(Image.open(eight_bit).convert("RGB")) / 255
    height, width, _ = pixels.shape
    # The wood is half as tall as it's wide, and repeats, so it goes in twice.
    return np.tile(pixels, (width // height, 1, 1))


def to_linear(srgb):
    return np.where(srgb <= 0.04045, srgb / 12.92, ((srgb + 0.055) / 1.055) ** 2.4)


def to_srgb(linear):
    return np.where(linear <= 0.0031308, linear * 12.92, 1.055 * linear ** (1 / 2.4) - 0.055)


def unit(normals):
    return normals / np.linalg.norm(normals, axis=2, keepdims=True)


def chain(level, side, finish):
    """Returns every mip level from this side down, each the average of the one above."""
    levels = [finish(level)]
    while len(levels[-1]) > 1:
        above = levels[-1]
        levels.append(finish((above[::2, ::2] + above[1::2, ::2] + above[::2, 1::2] + above[1::2, 1::2]) / 4))
    return [level for level in levels if len(level) <= side]


def colour_levels(pixels, side):
    levels = [to_srgb(level) for level in chain(to_linear(pixels), side, lambda level: level)]
    return [np.dstack([level, np.ones(level.shape[:2])]) for level in levels]


def normal_levels(pixels, side):
    levels = [level * 0.5 + 0.5 for level in chain(pixels * 2 - 1, side, unit)]
    return [level[..., [0, 0, 0, 1]] for level in levels]


def write_dds(path, levels):
    """Writes RGBA8 levels as a DDS, which is the one format that takes mips into `basisu`."""
    side = len(levels[0])
    header = struct.pack("<7I44x", 124, 0x2100F, side, side, side * 4, 0, len(levels))
    header += struct.pack("<2I4x5I", 32, 0x41, 32, 0xFF, 0xFF00, 0xFF0000, 0xFF000000)
    header += struct.pack("<I16x", 0x401008)
    pixels = b"".join((level * 255).round().clip(0, 255).astype(np.uint8).tobytes() for level in levels)
    path.write_bytes(b"DDS " + header + pixels)


def write_ktx2(path, layers, options, scratch):
    sources = []
    for index, levels in enumerate(layers):
        sources.append(scratch / f"{index}.dds")
        write_dds(sources[-1], levels)
    if len(sources) > 1:
        options = [*options, "-tex_type", "2darray"]
    command = ["basisu", "-uastc", "-uastc_level", "3", *options, *sources, "-output_file", path]
    subprocess.run([str(part) for part in command], check=True, stdout=subprocess.DEVNULL)
    print(f"{path.relative_to(CARTS)}: {path.stat().st_size / 1e6:.1f} MB")


def main(folder):
    with tempfile.TemporaryDirectory() as scratch:
        scratch = pathlib.Path(scratch)
        for target, names, side in [
            (CARTS / "shadows/data/carpet", ["Carpet003"], 2048),
            (CARTS / "shadows_hybrid/data/materials", LAYERS, 1024),
        ]:
            colour = [colour_levels(read(folder, name, "Color", scratch), side) for name in names]
            normal = [normal_levels(read(folder, name, "NormalDX", scratch), side) for name in names]
            write_ktx2(target.with_name(target.name + "_colour.ktx2"), colour, ["-srgb"], scratch)
            write_ktx2(target.with_name(target.name + "_normal.ktx2"), normal, ["-linear"], scratch)
            # What the carts wear until they've loaded.
            for name, levels in zip(names, colour):
                print(f"  {name}'s average colour: {(levels[-1][0, 0, :3] * 255).round().astype(int).tolist()}")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(pathlib.Path(sys.argv[1]))
