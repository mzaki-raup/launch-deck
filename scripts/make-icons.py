"""Builds every icon size from assets/icon/launchdeck.png (the 512 px source).

Writes, under assets/icon/:
  LaunchDeck.ico      16, 20, 24, 32, 40, 48, 64, 128, 256 px: the exe and the
                      tray (the tray picks 16/20/24/32 by DPI)
  launchdeck-128.png  the README
  LaunchDeck.res      the compiled icon resource the exe links (Windows only;
                      needs rc.exe from the Windows SDK)

Run it again whenever the source changes:  python -I scripts/make-icons.py
"""

import pathlib
import shutil
import subprocess
import sys

from PIL import Image, ImageFilter

ROOT = pathlib.Path(__file__).resolve().parent.parent
ICON = ROOT / "assets" / "icon"
ICO_SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]


def square_master(src: Image.Image) -> Image.Image:
    """Crops the transparent margin and centres the art on a square canvas."""
    alpha = src.getchannel("A").point(lambda a: 255 if a > 128 else 0)
    left, top, right, bottom = alpha.getbbox()
    art = src.crop((left, top, right, bottom))
    side = max(art.size)
    canvas = Image.new("RGBA", (side, side), (0, 0, 0, 0))
    canvas.paste(art, ((side - art.width) // 2, (side - art.height) // 2))
    return canvas


def sized(master: Image.Image, px: int) -> Image.Image:
    out = master.resize((px, px), Image.LANCZOS)
    if px <= 32:
        # Small sizes lose edges to the downscale; a light unsharp mask restores them.
        out = out.filter(ImageFilter.UnsharpMask(radius=0.6, percent=60, threshold=0))
    return out


def find_rc() -> str | None:
    found = shutil.which("rc.exe")
    if found and "masm32" not in found.lower():
        return found
    kits = pathlib.Path(r"C:\Program Files (x86)\Windows Kits\10\bin")
    candidates = sorted(kits.glob(r"10.*\x64\rc.exe")) if kits.exists() else []
    return str(candidates[-1]) if candidates else None


def main() -> int:
    source = ICON / "launchdeck.png"
    master = square_master(Image.open(source).convert("RGBA"))
    images = [sized(master, px) for px in ICO_SIZES]
    # Pillow writes each size it is given when the largest is the base image.
    images[-1].save(ICON / "LaunchDeck.ico", format="ICO", sizes=[(p, p) for p in ICO_SIZES],
                    append_images=images[:-1])
    sized(master, 128).save(ICON / "launchdeck-128.png", optimize=True)

    rc = find_rc()
    if rc is None:
        print("rc.exe not found (install the Windows SDK); LaunchDeck.res not rebuilt", file=sys.stderr)
        return 1
    subprocess.run([rc, "/nologo", "/fo", str(ICON / "LaunchDeck.res"), str(ICON / "LaunchDeck.rc")],
                   check=True, cwd=ICON)
    print("icons written to", ICON)
    return 0


if __name__ == "__main__":
    sys.exit(main())
