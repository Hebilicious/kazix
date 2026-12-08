# Media size fixtures

Real files for kazix's media-size proofs, each encoded by ffmpeg
`N-47683-g0e8eb07980-static` (the `@ffmpeg-installer/linux-x64` 4.1.0 build the
repository pins), with the size `ffmpeg -i <file>` reports. Regenerate one with
its command, from this directory.

| File                   | Size  | Command                                                                                                                |
| ---------------------- | ----- | ---------------------------------------------------------------------------------------------------------------------- |
| `screenshot.png`       | 48×30 | `ffmpeg -f lavfi -i "color=c=0x1f3b5c:s=48x30" -frames:v 1 screenshot.png`                                             |
| `screenshot.jpg`       | 64×36 | `ffmpeg -f lavfi -i "color=c=0x1f3b5c:s=64x36" -frames:v 1 screenshot.jpg`                                             |
| `lossy.webp` (VP8)     | 90×50 | `ffmpeg -f lavfi -i "color=c=0x1f3b5c:s=90x50" -frames:v 1 -c:v libwebp -lossless 0 lossy.webp`                        |
| `lossless.webp` (VP8L) | 30×20 | `ffmpeg -f lavfi -i "color=c=0x1f3b5c:s=30x20" -frames:v 1 -c:v libwebp -lossless 1 lossless.webp`                     |
| `extended.webp` (VP8X) | 70×40 | `ffmpeg -f lavfi -i "color=c=0x1f3b5c@0.5:s=70x40,format=yuva420p" -frames:v 1 -c:v libwebp -lossless 0 extended.webp` |
| `clip.mp4`             | 80×50 | `ffmpeg -f lavfi -i "testsrc=s=80x50:r=10:d=0.5" -c:v libx264 -pix_fmt yuv420p -movflags +faststart clip.mp4`          |
