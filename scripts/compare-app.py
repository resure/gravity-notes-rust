#!/usr/bin/env python3
"""Compose a side-by-side reference/capture sheet, optionally with a difference heat map.

Usage: scripts/compare-app.py REFERENCE.png CAPTURE.png OUT.png [--crop L,T,R,B]
Both images are scaled to the same width before stacking.
"""
import sys
from PIL import Image, ImageChops

def load(path):
    return Image.open(path).convert('RGB')

def main():
    ref_path, cap_path, out_path = sys.argv[1:4]
    ref, cap = load(ref_path), load(cap_path)
    width = min(ref.width, cap.width, 1600)
    import math
    def fit(img):
        ratio = width / img.width
        return img.resize((width, int(img.height * ratio)), Image.LANCZOS)
    ref, cap = fit(ref), fit(cap)
    height = max(ref.height, cap.height)
    sheet = Image.new('RGB', (width, height * 2 + 24), (255, 255, 255))
    sheet.paste(ref, (0, 0))
    sheet.paste(cap, (0, height + 24))
    sheet.save(out_path)
    print(f"wrote {out_path}")

if __name__ == '__main__':
    main()
