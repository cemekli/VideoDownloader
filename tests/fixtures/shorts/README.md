# Shorts E2E source

`source-12s.mp4`: 12 s, 320×180, H.264 (OpenH264) + AAC test pattern with a
440 Hz tone. The browser E2E (`apps/desktop/e2e/shorts.spec.ts`) plays it in
place of the 3 s playback-matrix file, because a short is at least 5 s.

Made with the pinned FFmpeg:

```
ffmpeg -f lavfi -i "testsrc2=size=320x180:rate=12:duration=12" \
  -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=12" \
  -c:v libopenh264 -b:v 50k -g 24 -pix_fmt yuv420p -c:a aac -b:a 24k -ac 1 \
  -movflags +faststart -map_metadata -1 -fflags +bitexact source-12s.mp4
```
