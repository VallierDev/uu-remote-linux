The `red-{420,444}.{h264,hevc}` fixtures contain six synthetic 32x32 red IDRs,
not desktop captures. Their decoded pixel formats are yuv420p and yuv444p.
They let the CLI decoder test run without requiring encoders at test time.

Generated with FFmpeg (substitute `420` / `444` for `CHROMA`):

```sh
ffmpeg -f lavfi -i color=c=red:s=32x32:r=10 -frames:v 6 -pix_fmt yuvCHROMAp \
  -c:v libx264 -threads 1 -preset ultrafast -tune zerolatency -g 1 \
  -f h264 red-CHROMA.h264
ffmpeg -f lavfi -i color=c=red:s=32x32:r=10 -frames:v 6 -pix_fmt yuvCHROMAp \
  -c:v libx265 -threads 1 -preset ultrafast -tune zerolatency -g 1 \
  -x265-params pools=none:frame-threads=1:log-level=none:info=0 \
  -f hevc red-CHROMA.hevc
```

The `resize-{small,large}.{h264,hevc}` fixtures contain twelve synthetic pictures:
32x32 red or 64x48 blue. Each stream supplies its parameter sets and IDR once,
then eleven dependent pictures. Concatenating small → large → small checks that
the decoder survives size changes without asking the host to repeat its headers.
The fixed-canvas test also checks that the picture aspect follows the stream.

Generated with the commands above, using `-frames:v 12`, the corresponding size
and color, and replacing `-g 1` with:

```sh
# H.264
-x264-params keyint=60:min-keyint=60:scenecut=0:repeat-headers=1:aud=1:bframes=0
# H.265
-x265-params keyint=60:min-keyint=60:scenecut=0:repeat-headers=1:aud=1:bframes=0:pools=none:frame-threads=1:log-level=none:info=0
```
