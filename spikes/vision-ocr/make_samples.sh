#!/bin/sh
# Renders the OCR sample images with ImageMagick and macOS system fonts. The text is invented.
set -eu
out=${1:-samples}
mkdir -p "$out"
sans=/System/Library/Fonts/Helvetica.ttc
cjk="/System/Library/Fonts/ヒラギノ角ゴシック W6.ttc"
magick -size 800x1200 xc:'#1d2b3a' -fill '#f2e6c9' -font "$sans" \
  -pointsize 96 -gravity north -annotate +0+220 'THE QUIET\nHARBOUR' \
  -pointsize 48 -annotate +0+560 'Ada Penrose' \
  -pointsize 32 -gravity south -annotate +0+120 'A Novel' "$out/cover.png"
magick -size 900x300 xc:white -fill black -font "$sans" \
  -pointsize 56 -gravity center -annotate +0-50 'ISBN 978-0-14-103614-4' \
  -pointsize 40 -annotate +0+60 'Price £8.99' "$out/label.png"
magick "$out/cover.png" -background '#1d2b3a' -rotate 7 -attenuate 0.6 +noise Gaussian -blur 0x1.2 -quality 85 "$out/cover-rotated-noisy.jpg"
magick -size 900x400 xc:white -fill black -font "$cjk" \
  -pointsize 64 -gravity north -annotate +0+60 'Björk — Homogenic' \
  -pointsize 64 -annotate +0+220 '千と千尋の神隠し' "$out/unicode.png"
