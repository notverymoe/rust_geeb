#!/usr/bin/env python3
"""Makes the files in the textures cart's `data/`, which are too large to keep in git.

Usage: carts/textures/make-data.py

It needs numpy, Pillow, ImageMagick 7 (with OpenEXR), and the `basisu`, `cjxl` and `zstd` tools.

Every picture is the shadows cart's carpet under a tint, with its name on it, and a different colour in each corner: red,
green, blue and yellow, clockwise from the top left. So a picture that's turned, swapped or in the wrong layer shows. The
ones with alpha fade out towards the corners, where only the name shows it.
"""

import pathlib
import struct
import subprocess
import tempfile
import zlib
from concurrent.futures import ThreadPoolExecutor

import numpy as np
from PIL import Image, ImageDraw, ImageFont

CART = pathlib.Path(__file__).resolve().parent
DATA = CART / "data"
CARPET = Image.open(CART.parent / "shadows/data/carpet_colour.png").convert("RGB")

TINTS = [(255, 255, 255), (255, 150, 150), (150, 255, 150), (150, 150, 255), (255, 255, 140), (140, 255, 255)]
TINTS += [(255, 140, 255), (255, 200, 130), (200, 130, 255), (130, 255, 200), (190, 190, 190), (230, 230, 100)]


def picture(side, name, layer=None, alpha=False):
    """Returns a square picture with its name, and its layer's number if it has one."""
    image = Image.new("RGB", (side, side))
    for y in range(0, side, CARPET.height):
        for x in range(0, side, CARPET.width):
            image.paste(CARPET, (x, y))
    down, across = np.mgrid[0:side, 0:side] / side
    light = (0.7 + 0.8 * across + 0.8 * down)[..., None]
    tint = np.array(TINTS[layer or 0]) / 255
    image = Image.fromarray(np.clip(np.asarray(image) * light * tint, 0, 255).astype(np.uint8))

    draw = ImageDraw.Draw(image)
    corner = side // 8
    last = side - 1
    draw.rectangle((0, 0, corner, corner), "red")
    draw.rectangle((last - corner, 0, last, corner), (0, 255, 0))
    draw.rectangle((last - corner, last - corner, last, last), "blue")
    draw.rectangle((0, last - corner, corner, last), "yellow")
    text = name if layer is None else f"{name}\n{layer}"
    size = side // 10
    while ImageDraw.Draw(image).multiline_textbbox((0, 0), text, ImageFont.load_default(size))[2] > side * 0.9:
        size -= 1
    draw.multiline_text(
        (side / 2, side / 2), text, "white", ImageFont.load_default(size),
        anchor="mm", align="center", stroke_width=max(side // 128, 1), stroke_fill="black",
    )
    if alpha:
        # Opaque in the middle, a quarter at the middle of each edge, and clear in the corners.
        distance = np.hypot(across - 0.5, down - 0.5)
        image.putalpha(Image.fromarray((np.clip(1.5 - 2.5 * distance, 0, 1) * 255).astype(np.uint8)))
    return image


def run(*command):
    subprocess.run([str(part) for part in command], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def write_ktx2(path, image, scheme):
    """Writes plain RGBA8 sRGB pixels with every mip level, packed with Zstandard (2) or zlib (3)."""
    levels = []
    side = image.width
    while side > 0:
        raw = image.convert("RGBA").resize((side, side), Image.Resampling.BOX).tobytes()
        if scheme == 2:
            packed = subprocess.run(["zstd", "-q", "-c", "-10"], input=raw, stdout=subprocess.PIPE, check=True).stdout
        else:
            packed = zlib.compress(raw)
        levels.append((packed, len(raw)))
        side //= 2

    samples = b"".join(
        struct.pack("<HBBIII", 8 * index, 7, label, 0, 0, 255) for index, label in enumerate([0, 1, 2, 31])
    )
    block = 24 + len(samples)
    descriptor = struct.pack("<IIHHBBBB", block + 4, 0, 2, block, 1, 1, 2, 0) + bytes(12) + samples
    description_start = 80 + 24 * len(levels)
    offset = description_start + len(descriptor)
    places = {}
    # The smallest is first.
    for index in reversed(range(len(levels))):
        places[index] = offset
        offset += len(levels[index][0])
    file = b"\xabKTX 20\xbb\r\n\x1a\n"
    file += struct.pack("<9I", 43, 1, image.width, image.height, 0, 0, 1, len(levels), scheme)
    file += struct.pack("<4I2Q", description_start, len(descriptor), 0, 0, 0, 0)
    for index, (packed, length) in enumerate(levels):
        file += struct.pack("<3Q", places[index], len(packed), length)
    file += descriptor + b"".join(packed for packed, _ in reversed(levels))
    path.write_bytes(file)


def png(name, image):
    image.save(DATA / f"{name}.png", compress_level=6)


def basis(name, images, *options):
    """Writes a Basis file with every mip level."""
    with tempfile.TemporaryDirectory() as folder:
        sources = []
        for index, image in enumerate(images):
            sources.append(f"{folder}/{index:02}.png")
            image.save(sources[-1], compress_level=1)
        run("basisu", *options, "-mipmap", *sources, "-output_file", DATA / f"{name}.ktx2")


def through_png(name, image, *command):
    """Runs a tool that takes a PNG, which goes where the command has `None`."""
    with tempfile.TemporaryDirectory() as folder:
        source = f"{folder}/source.png"
        image.save(source, compress_level=1)
        run(*(source if part is None else part for part in command), DATA / name)


def hdr(name, extension, side):
    """Writes the picture in linear light with its brightest parts at 4."""
    through_png(
        f"{name}.{extension}", picture(side, name), "magick", None,
        "-colorspace", "RGB", "-evaluate", "Multiply", "4", *(["-compress", "ZIP"] if extension == "exr" else []),
    )


def jxl_hdr(name, side):
    """The same in floats, through a PFM, which can't say that it's linear."""
    with tempfile.TemporaryDirectory() as folder:
        picture(side, name).save(f"{folder}/source.png")
        run("magick", f"{folder}/source.png", "-colorspace", "RGB", "-evaluate", "Multiply", "4", f"{folder}/source.pfm")
        run("cjxl", "-d", "1", "-e", "5", "-x", "color_space=RGB_D65_SRG_Rel_Lin", f"{folder}/source.pfm", DATA / f"{name}.jxl")


def basis_hdr(name, side):
    with tempfile.TemporaryDirectory() as folder:
        picture(side, name).save(f"{folder}/source.png")
        run("magick", f"{folder}/source.png", "-colorspace", "RGB", "-evaluate", "Multiply", "4", f"{folder}/source.exr")
        run("basisu", "-hdr", "-mipmap", f"{folder}/source.exr", "-output_file", DATA / f"{name}.ktx2")


def sheet(name, side, columns):
    image = Image.new("RGB", (side, side))
    tile = side // columns
    for index in range(columns * columns):
        image.paste(picture(tile, name, index % len(TINTS)), (index % columns * tile, index // columns * tile))
    png(name, image)


def normal_map(name, side):
    """X in red, green and blue, and Y in alpha, as Basis keeps two channels."""
    height = np.asarray(picture(side, name).convert("L"), np.float32) / 255
    down, across = np.gradient(height)
    normal = np.stack([-across * 4, -down * 4, np.ones_like(height)], -1)
    normal /= np.linalg.norm(normal, axis=-1, keepdims=True)
    image = Image.fromarray(((normal * 0.5 + 0.5) * 255).round().astype(np.uint8))
    basis(name, [image], "-uastc", "-linear", "-separate_rg_to_color_alpha")


def damaged():
    """Files that have to be errors: cut short and damaged part-way."""
    whole = bytearray((DATA / "png-1024.png").read_bytes())
    (DATA / "png-cut-short.png").write_bytes(whole[: len(whole) // 2])
    middle = len(whole) // 2
    whole[middle : middle + 64] = bytes(64)
    (DATA / "png-damaged.png").write_bytes(whole)

    packed = (DATA / "uastc-1024.ktx2").read_bytes()
    (DATA / "uastc-cut-short.ktx2").write_bytes(packed[: len(packed) // 2])


def huge():
    """Files that say they're 40000 pixels a side, which is more than a texture or wasm's memory holds.

    There's no WebP, which can't have a side over 16383.
    """
    side = 40000

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    header = struct.pack(">2I5B", side, side, 8, 2, 0, 0, 0)
    file = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(bytes(1000))) + chunk(b"IEND", b"")
    (DATA / "png-huge.png").write_bytes(file)

    # The rest are the size of another file until their headers are changed.
    file = bytearray((DATA / "jpeg-1024.jpg").read_bytes())
    # The frame's marker, length and precision come before its height and width.
    frame = file.index(b"\xff\xc0") + 5
    file[frame : frame + 4] = struct.pack(">2H", side, side)
    (DATA / "jpeg-huge.jpg").write_bytes(file)

    file = (DATA / "radiance-2048.hdr").read_bytes()
    assert b"-Y 2048 +X 2048\n" in file
    file = file.replace(b"-Y 2048 +X 2048\n", f"-Y {side} +X {side}\n".encode(), 1)
    (DATA / "radiance-huge.hdr").write_bytes(file[:100000])

    file = bytearray((DATA / "exr-2048.exr").read_bytes())
    for window in [b"dataWindow\0box2i\0", b"displayWindow\0box2i\0"]:
        start = file.index(window) + len(window) + 4
        file[start : start + 16] = struct.pack("<4i", 0, 0, side - 1, side - 1)
    (DATA / "exr-huge.exr").write_bytes(file)

    file = (DATA / "jxl-1024.jxl").read_bytes()
    assert file[:2] == b"\xff\x0a", "it's in a container"
    # Bits are read from the lowest up. The first says whether the sides are small multiples of 8. Then two give the
    # number of bits in the height, which is stored less one, and three the shape, where 1 is square.
    bits = int.from_bytes(file[2:], "little")
    assert bits & 1 == 0
    length = [9, 13, 18, 30][bits >> 1 & 3]
    assert (bits >> 3 & (1 << length) - 1) + 1 == 1024 and bits >> 3 + length & 7 == 1
    bits = bits >> 3 + length << 3 + 18 | (side - 1) << 3 | 2 << 1
    (DATA / "jxl-huge.jxl").write_bytes(file[:2] + bits.to_bytes(len(file) + 2, "little"))


def main():
    DATA.mkdir(exist_ok=True)
    jobs = []
    with ThreadPoolExecutor(8) as pool:
        def add(function, *arguments):
            jobs.append(pool.submit(function, *arguments))

        for side in [256, 512, 1024, 2048]:
            add(lambda side=side: png(f"png-{side}", picture(side, f"png-{side}")))
        for side in [1024, 2048]:
            add(lambda side=side: png(f"png-alpha-{side}", picture(side, f"png-alpha-{side}", alpha=True)))
            add(lambda side=side: picture(side, f"jpeg-{side}").save(DATA / f"jpeg-{side}.jpg", quality=90))
            for alpha in [False, True]:
                name = f"webp-alpha-{side}" if alpha else f"webp-{side}"
                add(lambda side=side, name=name, alpha=alpha:
                    picture(side, name, alpha=alpha).save(DATA / f"{name}.webp", quality=90))
                name = f"jxl-alpha-{side}" if alpha else f"jxl-{side}"
                add(lambda side=side, name=name, alpha=alpha:
                    through_png(f"{name}.jxl", picture(side, name, alpha=alpha), "cjxl", "-d", "1", "-e", "5", None))
        add(sheet, "png-sheet-2048", 2048, 4)
        add(hdr, "exr-2048", "exr", 2048)
        add(hdr, "radiance-2048", "hdr", 2048)
        for side in [1024, 2048]:
            add(jxl_hdr, f"jxl-hdr-{side}", side)
        add(lambda: write_ktx2(DATA / "pixels-zstd-2048.ktx2", picture(2048, "pixels-zstd-2048"), 2))
        add(lambda: write_ktx2(DATA / "pixels-zlib-2048.ktx2", picture(2048, "pixels-zlib-2048"), 3))

        for kind, options in [("uastc", ["-uastc"]), ("etc1s", [])]:
            for side in [512, 1024, 2048]:
                name = f"{kind}-{side}"
                add(lambda name=name, side=side, options=options: basis(name, [picture(side, name)], *options))
            name = f"{kind}-alpha-2048"
            add(lambda name=name, options=options: basis(name, [picture(2048, name, alpha=True)], *options))
            for suffix, side, count, type_ in [
                ("array", 512, 8, "2darray"), ("cube", 512, 6, "cubemap"), ("cube-array", 256, 12, "cubemap")
            ]:
                name = f"{kind}-{suffix}"
                add(lambda name=name, side=side, count=count, type_=type_, options=options:
                    basis(name, [picture(side, name, layer) for layer in range(count)], *options, "-tex_type", type_))
        add(normal_map, "uastc-normal-1024", 1024)
        add(basis_hdr, "uastc-hdr-1024", 1024)
        for job in jobs:
            job.result()
    damaged()
    huge()
    files = [file for file in DATA.iterdir() if file.name != ".gitignore"]
    print(f"{len(files)} files, {sum(file.stat().st_size for file in files) / 2**20:.0f} MiB, in {DATA}")


main()
