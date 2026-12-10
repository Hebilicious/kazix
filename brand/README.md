# Kazix Brand & Artwork

Visual identity assets and the hybrid multi-plane + WebGPU/WebGL2 `LivingPlate` moving hero for Kazix.

## Palette

| Role | Hex | Usage |
| --- | --- | --- |
| Atelier basalt ground | `#0e1318` | Favicon tile, dark UI backdrop, GitHub App mark background |
| Visor and outlines | `#12161c` | Visor socket, light-background stroke definition |
| Porcelain ceramic lit | `#e8e6e1` | Primary helm and armor facets |
| Ceramic shadow / bevel | `#b8b6b0` / `#8c8b87` | Secondary helm shading and jaw bevel |
| Violet optic / core | `#a855f7` / `#c084fc` | Visor slit, crest stripe, singularity and prism accents |
| Forged obsidian blades | `#1f262e` / `#334155` | Triple scythe claws (`#94a3b8` / `#cbd5e1` edge highlights) |

## Assets

- **README banner:** [`docs/assets/kazix-banner.jpg`](../docs/assets/kazix-banner.jpg) (`1600×600`, `8:3` progressive JPEG with embedded custom `KAZIX` wordmark)
- **Wordmark, monogram & favicons:** [`wordmark.svg`](wordmark.svg) (`600×120`, 5-letter custom porcelain/obsidian-scythe wordmark for web headers), [`mark.svg`](mark.svg) (`64×64`, geometric `K` hallmark), and simplified head-and-claws favicons engineered for `<= 32px`: [`favicon.svg`](favicon.svg) (`32×32` on rounded `#0e1318` tile), [`favicon.ico`](favicon.ico) (16/32/48), [`favicon-32.png`](favicon-32.png), [`favicon-16.png`](favicon-16.png), [`apple-touch-icon.png`](apple-touch-icon.png) (`180×180`)
- **GitHub App (`kazix-release`) avatar:** canonical bust vector [`github-app/kazix-release-avatar.svg`](github-app/kazix-release-avatar.svg) (`512×512`, circular-safe) with raster exports [`github-app/kazix-release-avatar.png`](github-app/kazix-release-avatar.png) (`1024×1024`) and [`github-app/kazix-release-avatar-512.png`](github-app/kazix-release-avatar-512.png) (`512×512`), plus the simplified `<= 32px` optical-size companion [`github-app/kazix-release-avatar-sm.svg`](github-app/kazix-release-avatar-sm.svg) with [`github-app/kazix-release-avatar-32.png`](github-app/kazix-release-avatar-32.png) and [`github-app/kazix-release-avatar-16.png`](github-app/kazix-release-avatar-16.png)
- **Hybrid moving hero (`LivingPlate` + native RGBA multi-plane parallax):** responsive AVIF/WebP plates, lossless RGB `data.webp` (R = depth, G = matte, B = cut mask), and bleed-protected native transparent RGBA layers (`z-mid.webp`, `z-near.webp`) under [`hero/assets/`](hero/assets/), paired with the WebGPU-first / WebGL2-fallback runtime in [`hero/src/`](hero/src/) and standalone preview in [`hero/preview.html`](hero/preview.html)

## Hybrid LivingPlate hero

`mountPlate` combines native multi-plane 2.5D parallax (`z-scene` + Z-sandwiched `KAZIX` display typography + native transparent RGBA `z-mid` mascot + `z-near` foreground framing) with AcidCat-style hardware-GPU shading (4-step depth parallax, rotating chest Einstein-ring singularity, violet prism cascade wave, warm tungsten lamp glow, depth-normal porcelain and brass speculars, and floating atelier dust motes).

- Frames the still `<picture>` immediately with zero GPU requirement.
- Disables motion and skips GPU downloads entirely under `prefers-reduced-motion: reduce` (or `?reducedMotion=1`).
- Probes hardware WebGPU / WebGL2 before fetching GPU textures, pauses off-screen via `IntersectionObserver` and `visibilitychange`, and adapts resolution scale to preserve frame budget.

Preview locally from the repository root:

```sh
python3 -m http.server 8787
# Open http://127.0.0.1:8787/brand/hero/preview.html
```

Rebuild the preview bundle after editing [`hero/src/`](hero/src/):

```sh
bun build brand/hero/src/preview-entry.ts --outfile brand/hero/preview.js --target browser --minify
```

Regenerate depth/matte/cut maps and packed AVIF/WebP + RGBA layers from `<workdir>` (`key-art-wide.png`, `plate-wide@2x.png`, `clean-plate-wide.png`, `z-mid.png`, `z-near.png`):

```sh
uv run brand/art/derive.py <workdir>/key-art-wide.png <workdir>
nu brand/art/pack.nu <workdir> brand/hero/assets
```
