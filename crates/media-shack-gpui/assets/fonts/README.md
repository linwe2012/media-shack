# Inter 4.1

Unmodified [official release](https://github.com/rsms/inter/releases/tag/v4.1),
Inter-4.1.zip SHA-256: 9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e.
The SIL Open Font License is in ui/public/fonts/inter/LICENSE.txt and is bundled
with both apps. No download or local installation is needed.

GPUI's Apple backend picks a face by matching its weight from a list of
registered faces. Use the four official text faces (extras/ttf, 400–700)
rather than asking it to synthesize bold from a single variable face. The
WebView uses web/InterVariable.woff2 from the same archive for the full
100–900 range and automatic optical sizing. Keep both in sync on upgrades.
