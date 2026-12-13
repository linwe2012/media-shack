import { sampleHeatmapColor } from "./compare-helpers";

export interface DifferenceFrame {
  raw: Uint8ClampedArray;
  output: ImageData;
}

/** Reuse the two required canvas buffers. Raw, unamplified error is enough
 * to recolor the same pair without decoding or reading either source again. */
export function readDifference(
  ctx: CanvasRenderingContext2D, original: CanvasImageSource, encoded: CanvasImageSource,
  width: number, height: number,
): DifferenceFrame {
  ctx.drawImage(original, 0, 0, width, height);
  const raw = ctx.getImageData(0, 0, width, height).data;
  ctx.drawImage(encoded, 0, 0, width, height);
  const output = ctx.getImageData(0, 0, width, height);
  const data = output.data;
  for (let i = 0; i < raw.length; i += 4) {
    raw[i] = Math.abs(raw[i] - data[i]);
    raw[i + 1] = Math.abs(raw[i + 1] - data[i + 1]);
    raw[i + 2] = Math.abs(raw[i + 2] - data[i + 2]);
  }
  return { raw, output };
}

// For any supported gain the brightest stop is already reached when any
// channel >= ceil(255 / (0.65 * gain)). Memoize only the remaining triples,
// using their exact integer RGB difference; no quantization of luma or gain.
const tables = new Map<number, Uint32Array>();

function color(r: number, g: number, b: number, gain: number): number {
  const error = Math.max(0.114 * b + 0.587 * g + 0.299 * r, Math.max(b, g, r) * 0.65);
  const [hr, hg, hb] = sampleHeatmapColor(error * gain / 255);
  return hr << 16 | hg << 8 | hb;
}

export function colorDifference(frame: DifferenceFrame, heatmap: boolean, gain: number): ImageData {
  const { raw, output } = frame;
  const data = output.data;
  if (!heatmap) {
    // ImageData uses Uint8ClampedArray, so channels saturate at 255.
    for (let i = 0; i < data.length; i += 4) {
      data[i] = raw[i] * gain;
      data[i + 1] = raw[i + 1] * gain;
      data[i + 2] = raw[i + 2] * gain;
      data[i + 3] = 255;
    }
    return output;
  }
  const limit = gain === 4 || gain === 8 || gain === 16 ? Math.ceil(255 / (0.65 * gain)) : 0;
  let lut = tables.get(gain);
  if (!lut && limit) {
    lut = new Uint32Array(limit ** 3);
    tables.set(gain, lut);
  }
  for (let i = 0; i < data.length; i += 4) {
    const r = raw[i], g = raw[i + 1], b = raw[i + 2];
    let rgb = 0xffffff;
    if (!lut) rgb = color(r, g, b, gain);
    else if (r < limit && g < limit && b < limit) {
      const key = (r * limit + g) * limit + b;
      rgb = lut[key] || (lut[key] = color(r, g, b, gain));
    }
    data[i] = rgb >>> 16;
    data[i + 1] = (rgb >>> 8) & 255;
    data[i + 2] = rgb & 255;
    data[i + 3] = 255;
  }
  return output;
}
