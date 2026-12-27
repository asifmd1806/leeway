"""Package an original 4x2 transparent sprite sheet into the eight bundled avatars.

Requires Pillow. The input is artwork only (no UI screenshot or text).
Usage: python scripts/generate-bot-avatars.py figurines-sheet.png
"""
from pathlib import Path
import sys
from PIL import Image

ROOT = Path(__file__).resolve().parents[1] / "apps/desktop/ui/public/bot-avatars"
NAMES = ("atlas", "lumen", "ember", "sprout", "orbit", "echo", "prism", "bolt")
sheet = Image.open(sys.argv[1]).convert("RGBA")
for i, name in enumerate(NAMES):
    x, y = i % 4, i // 4
    cell = sheet.crop((round(x * sheet.width / 4), round(y * sheet.height / 2),
                       round((x + 1) * sheet.width / 4), round((y + 1) * sheet.height / 2)))
    alpha = cell.getchannel("A")
    box = alpha.point(lambda p: 255 if p >= 64 else 0).getbbox()
    if not box:
        raise ValueError(f"Missing portrait: {name}")
    # Trim transparent margins and very faint stray pixels, while keeping edge antialiasing.
    cell.putalpha(alpha.point(lambda p: 0 if p < 16 else p))
    left, top, right, bottom = box
    crop = cell.crop((max(0, left - 4), max(0, top - 4),
                      min(cell.width, right + 4), min(cell.height, bottom + 4)))
    crop.thumbnail((236, 236), Image.Resampling.LANCZOS)
    out = Image.new("RGBA", (256, 256))
    out.paste(crop, ((256 - crop.width) // 2, (256 - crop.height) // 2))
    out.save(ROOT / f"{name}.png", optimize=True)
