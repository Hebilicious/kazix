#!/usr/bin/env nu
# Pack derived depth/matte/cut textures, native RGBA multi-plane layers, and responsive AVIF/WebP hero plates.
# Usage: nu brand/art/pack.nu <workdir> [outdir]

def encode-avif [quality: int, input: string, output: string] {
  ^avifenc --speed 3 --yuv 444 --depth 8 --qcolor ($quality | into string) --jobs all $input $output
}

def main [workdir: string, outdir: string = "brand/hero/assets"] {
  let src = ($workdir | path expand)
  let out = ($outdir | path expand)
  mkdir $out

  let crop_x = 420
  let crop_width = 1560
  let height = 1028

  let key_art = ($src | path join "key-art-wide.png")
  let key_art_2x = ($src | path join "plate-wide@2x.png")
  let clean = ($src | path join "clean-plate-wide.png")
  let depth = ($src | path join "depth.png")
  let matte = ($src | path join "matte.png")
  let cut = ($src | path join "cut-mask.png")
  let z_mid = ($src | path join "z-mid.png")
  let z_near = ($src | path join "z-near.png")

  ^magick $depth $matte $cut -colorspace gray -combine -strip -define webp:lossless=true -define webp:exact=true -define webp:method=6 ($out | path join "data.webp")

  ^magick $key_art -strip -quality 92 -define webp:method=6 ($out | path join "plate.webp")
  encode-avif 62 $key_art ($out | path join "plate.avif")

  let phone_png = ($out | path join "phone.png")
  let phone_840_png = ($out | path join "phone-840.png")
  ^magick $key_art -crop $"($crop_width)x($height)+($crop_x)+0" +repage $phone_png
  encode-avif 62 $phone_png ($out | path join "phone.avif")
  ^magick $phone_png -filter Lanczos -resize 840x $phone_840_png
  encode-avif 62 $phone_840_png ($out | path join "phone-840.avif")
  rm -f $phone_png $phone_840_png

  if ($key_art_2x | path exists) {
    let plate_2x_tmp = ($out | path join "plate@2x.tmp.png")
    let phone_2x_tmp = ($out | path join "phone@2x.tmp.png")
    ^magick $key_art_2x -unsharp 0x1.0+0.6+0.01 -strip $plate_2x_tmp
    ^magick $plate_2x_tmp -quality 82 -define webp:method=6 ($out | path join "plate@2x.webp")
    encode-avif 56 $plate_2x_tmp ($out | path join "plate@2x.avif")
    ^magick $plate_2x_tmp -crop $"($crop_width * 2)x($height * 2)+($crop_x * 2)+0" +repage $phone_2x_tmp
    encode-avif 56 $phone_2x_tmp ($out | path join "phone@2x.avif")
    rm -f $plate_2x_tmp $phone_2x_tmp
  }

  ^magick $clean -strip -quality 84 -define webp:method=6 ($out | path join "clean.webp")
  encode-avif 55 $clean ($out | path join "clean.avif")

  if ($z_mid | path exists) {
    ^magick $z_mid -strip -quality 90 -define webp:method=6 -define webp:alpha-quality=100 ($out | path join "z-mid.webp")
  }
  if ($z_near | path exists) {
    ^magick $z_near -strip -quality 86 -define webp:method=6 -define webp:alpha-quality=100 ($out | path join "z-near.webp")
  }

  ls $out | select name size
}
