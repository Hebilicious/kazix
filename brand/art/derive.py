# /// script
# requires-python = ">=3.12"
# dependencies = ["torch", "torchvision", "transformers<5", "pillow", "numpy", "timm", "einops", "kornia", "accelerate", "scipy"]
# ///
"""Derive depth, foreground matte, and parallax cut mask for Kazix's LivingPlate hero."""

import argparse
from pathlib import Path

import numpy as np
import torch
from PIL import Image
from scipy.ndimage import binary_dilation, gaussian_filter
from torchvision import transforms
from transformers import (
    AutoModelForImageSegmentation,
    Swin2SRForImageSuperResolution,
    Swin2SRImageProcessor,
    pipeline,
)


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="Input key-art plate (e.g. 2400x1028 PNG)")
    parser.add_argument("outdir", type=Path, help="Output directory for depth/matte/cut maps")
    parser.add_argument(
        "--upscale",
        action="store_true",
        help="Also generate a 2x Swin2SR plate when no native >=4800px master is available",
    )
    return parser.parse_args()


def main() -> None:
    args = parse_args()
    args.outdir.mkdir(parents=True, exist_ok=True)
    device = "cuda" if torch.cuda.is_available() else "cpu"
    print("device", device, flush=True)
    image = Image.open(args.source).convert("RGB")

    depth = pipeline("depth-estimation", model="depth-anything/Depth-Anything-V2-Large-hf", device=device)
    result = depth(image)
    d = np.array(result["predicted_depth"].squeeze().cpu(), dtype=np.float32)
    d = (d - d.min()) / max(float(d.max() - d.min()), 1e-6)
    Image.fromarray((d * 65535).astype(np.uint16)).resize(image.size, Image.BICUBIC).save(args.outdir / "depth16.png")
    Image.fromarray((d * 255).astype(np.uint8)).resize(image.size, Image.BICUBIC).save(args.outdir / "depth.png")
    print("depth done", flush=True)
    del depth
    if torch.cuda.is_available():
        torch.cuda.empty_cache()

    model = AutoModelForImageSegmentation.from_pretrained("ZhengPeng7/BiRefNet", trust_remote_code=True).to(device).eval()
    if device == "cuda":
        model = model.half()
    prep = transforms.Compose(
        [
            transforms.Resize((1024, 1024)),
            transforms.ToTensor(),
            transforms.Normalize([0.485, 0.456, 0.406], [0.229, 0.224, 0.225]),
        ]
    )
    tensor = prep(image).unsqueeze(0).to(device)
    if device == "cuda":
        tensor = tensor.half()
    with torch.no_grad():
        pred = model(tensor)[-1].sigmoid().float().cpu()[0, 0].numpy()
    matte_img = Image.fromarray((pred * 255).clip(0, 255).astype(np.uint8)).resize(image.size, Image.BICUBIC)
    matte_img.save(args.outdir / "matte.png")
    print("matte done", flush=True)
    del model
    if torch.cuda.is_available():
        torch.cuda.empty_cache()

    # Build a feathered dilated cut mask so the background reveals the clean plate cleanly behind silhouette edges.
    matte_arr = np.asarray(matte_img, dtype=np.float32) / 255.0
    dilated = binary_dilation(matte_arr > 0.25, iterations=18)
    cut = np.clip(gaussian_filter(dilated.astype(np.float32), sigma=6.0) * 1.15, 0.0, 1.0)
    cut = np.maximum(cut, matte_arr)
    Image.fromarray((cut * 255).round().astype(np.uint8)).save(args.outdir / "cut-mask.png")
    print("cut-mask done", flush=True)

    if not args.upscale:
        return

    processor = Swin2SRImageProcessor()
    sr = Swin2SRForImageSuperResolution.from_pretrained("caidas/swin2SR-realworld-sr-x4-64-bsrgan-psnr").to(device).eval()
    tile = 256
    w, h = image.size
    scale = 4
    canvas = np.zeros((h * scale, w * scale, 3), dtype=np.float32)
    weight = np.zeros((h * scale, w * scale, 1), dtype=np.float32)
    pad = 16
    for y in range(0, h, tile):
        for x in range(0, w, tile):
            x0, y0 = max(0, x - pad), max(0, y - pad)
            x1, y1 = min(w, x + tile + pad), min(h, y + tile + pad)
            crop = image.crop((x0, y0, x1, y1))
            inputs = processor(crop, return_tensors="pt").to(device)
            with torch.no_grad():
                o = sr(**inputs).reconstruction.squeeze().clamp(0, 1).cpu().numpy()
            o = np.moveaxis(o, 0, -1)[: (y1 - y0) * scale, : (x1 - x0) * scale]
            canvas[y0 * scale : y1 * scale, x0 * scale : x1 * scale] += o
            weight[y0 * scale : y1 * scale, x0 * scale : x1 * scale] += 1
    canvas /= np.maximum(weight, 1)
    big = Image.fromarray((canvas * 255).round().astype(np.uint8))
    big.resize((w * 2, h * 2), Image.LANCZOS).save(args.outdir / "plate@2x.png")
    print("upscale done", flush=True)


if __name__ == "__main__":
    main()
