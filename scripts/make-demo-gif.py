"""Assemble docs/demo/tilework.gif from the frames written by make-demo-gif.mjs.

Usage: python -X utf8 -I scripts/make-demo-gif.py <manifest.json> <out.gif>

Each frame is scaled to about 800 px wide. A small ring marks the mouse position
on frames where a drag is shown, so the movement is visible in the GIF.
"""

import json
import os
import sys

from PIL import Image, ImageDraw

TARGET_WIDTH = 800


def draw_cursor(img, pos, scale):
    x, y = pos["x"] * scale, pos["y"] * scale
    overlay = Image.new("RGBA", img.size, (0, 0, 0, 0))
    d = ImageDraw.Draw(overlay)
    r = 11
    d.ellipse((x - r, y - r, x + r, y + r), fill=(73, 226, 184, 70), outline=(73, 226, 184, 255), width=2)
    d.ellipse((x - 3, y - 3, x + 3, y + 3), fill=(255, 255, 255, 255))
    return Image.alpha_composite(img.convert("RGBA"), overlay).convert("RGB")


def main():
    manifest_path, out_path = sys.argv[1], sys.argv[2]
    with open(manifest_path, encoding="utf-8") as fh:
        manifest = json.load(fh)

    scale = TARGET_WIDTH / manifest["width"]
    size = (TARGET_WIDTH, round(manifest["height"] * scale))
    frames, durations = [], []
    for entry in manifest["frames"]:
        img = Image.open(entry["file"]).convert("RGB").resize(size, Image.LANCZOS)
        if entry.get("cursor"):
            img = draw_cursor(img, entry["cursor"], scale)
        frames.append(img.quantize(colors=128, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.NONE))
        durations.append(entry["durationMs"])

    frames[0].save(
        out_path,
        save_all=True,
        append_images=frames[1:],
        duration=durations,
        loop=0,
        optimize=True,
    )
    print(f"frames={len(frames)} size={size[0]}x{size[1]} bytes={os.path.getsize(out_path)}")


if __name__ == "__main__":
    main()
