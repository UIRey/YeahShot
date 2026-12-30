"""Prepare repeatable local inputs for tests/collageStress.cjs and collage_150_photos.

Set YS_COLLAGE_FIXTURES to a new directory, then run this script with a
DUTS-TE zip path. The images are resized test fixtures, not native HD photos.
"""
import io
import os
from pathlib import Path
import random
import sys
import zipfile

from PIL import Image, ImageOps

if __name__ == "__main__":
    dest = Path(os.environ["YS_COLLAGE_FIXTURES"])
    with zipfile.ZipFile(sys.argv[1]) as archive:
        names = sorted(n for n in archive.namelist() if n.endswith(".jpg"))
        sample = random.Random(213).sample(names, 150)
        dest.mkdir(parents=True, exist_ok=False)
        for i, name in enumerate(sample):
            with Image.open(io.BytesIO(archive.read(name))) as src:
                image = ImageOps.fit(src.convert("RGB"), (1920, 1080))
            for width in (1920, 1440, 480):
                tile = image if width == 1920 else image.resize((width, width * 9 // 16))
                tile.save(dest / f"{i}-{width}.png", compress_level=1)
