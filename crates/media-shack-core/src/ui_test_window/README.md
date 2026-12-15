# Synthetic UI test clips

Both files were generated entirely from FFmpeg color sources. There is no
recording, camera metadata, audio, hostname or user path. To regenerate in a
new empty directory with FFmpeg and libx264:

```sh
for pair in blue:0x1165b7 gold:0xd47705; do
  color=$(printf '%s' "$pair" | cut -d: -f2)
  name=$(printf '%s' "$pair" | cut -d: -f1)
  ffmpeg -nostdin -hide_banner -loglevel error -f lavfi \
    -i "color=c=$color:s=320x192:r=20:d=2[bg];color=c=white:s=32x80:r=20:d=2[bar];[bg][bar]overlay=x='(W-w)*t/2':y=56:shortest=1" \
    -c:v libx264 -pix_fmt yuv420p -threads 1 -bsf:v filter_units=remove_types=6 \
    -fflags +bitexact -flags:v +bitexact -map_metadata -1 -movflags +faststart "$name.mp4"
  ffmpeg -nostdin -v error -xerror -i "$name.mp4" -f null -
done
```

Keep the codec, geometry, duration and frame rate aligned with the recipe in
`mod.rs`. The app opens these fixtures without downloading tools or launching
a probe for each row.
