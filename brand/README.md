# Kazix Brand & Artwork

Visual identity assets and the WebGPU/WebGL2 `LivingPlate` moving hero for Kazix.

## Palette

| Role | Hex | Usage |
| --- | --- | --- |
| Storm basalt ground | `#0e1318` | Favicon tile, dark UI backdrop, GitHub App mark background |
| Visor and outlines | `#12161c` | Visor socket, light-background stroke definition |
| Ceramic lit | `#e8e6e1` | Primary helm and armor facets |
| Ceramic shadow / bevel | `#b8b6b0` / `#8c8b87` | Secondary helm shading and jaw bevel |
| Violet optic / core | `#a855f7` / `#c084fc` | Visor slit, crest stripe, singularity accent |
| Forged obsidian blades | `#1f262e` / `#334155` | Scythe blades (`#94a3b8` edge highlight) |

## Assets

- **README banner:** [`docs/assets/kazix-banner.jpg`](../docs/assets/kazix-banner.jpg) (`1600×600`, `8:3` progressive JPEG)
- **Brand mark & favicons:** [`mark.svg`](mark.svg) (`64×64`), [`favicon.svg`](favicon.svg) (`32×32` on `#0e1318` tile), [`favicon.ico`](favicon.ico) (16/32/48), [`favicon-32.png`](favicon-32.png), [`favicon-16.png`](favicon-16.png), [`apple-touch-icon.png`](apple-touch-icon.png) (`180×180`)
- **GitHub App (`kazix-release`) avatars:** [`github-app/kazix-release-avatar.png`](github-app/kazix-release-avatar.png) (`1024×1024`), [`github-app/kazix-release-avatar-512.png`](github-app/kazix-release-avatar-512.png) (`512×512`), and geometric emblem [`github-app/kazix-release-mark.png`](github-app/kazix-release-mark.png) (`512×512`)
- **Moving hero (`LivingPlate`):** responsive AVIF/WebP plates and lossless RGB `data.webp` (R = depth, G = matte, B = cut mask) under [`hero/assets/`](hero/assets/), paired with the WebGPU-first / WebGL2-fallback runtime in [`hero/src/`](hero/src/) and standalone preview in [`hero/preview.html`](hero/preview.html)

## LivingPlate hero

`mountPlate` frames the still `<picture>` immediately so the page renders without a GPU, skips GPU work entirely under `prefers-reduced-motion: reduce`, checks for a hardware WebGPU or WebGL2 renderer before fetching textures, pauses off-screen via `IntersectionObserver` and `visibilitychange`, and adapts resolution scale to maintain frame budget.

Preview locally from the repository root:

```sh
python3 -m http.server 8787
# Open http://127.0.0.1:8787/brand/hero/preview.html
```

Rebuild the preview bundle after editing [`hero/src/`](hero/src/):

```sh
bun build brand/hero/src/preview-entry.ts --outfile brand/hero/preview.js --target browser --minify
```

Regenerate depth/matte/cut maps and packed AVIF/WebP textures from a wide master plate (`2400×1028` + `4800×2056` + `clean-plate-wide.png` in `<workdir>`):

```sh
uv run brand/art/derive.py <workdir>/key-art-wide.png <workdir>
nu brand/art/pack.nu <workdir> brand/hero/assets
```
