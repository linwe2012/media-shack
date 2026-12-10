import type { CompatOverrides, EncodeRecipe } from "../app-domain";

const defaults = {
  best: { hevc: [17, "slower"], av1: [22, "3"] },
  balanced: { hevc: [20, "slow"], av1: [27, "5"] },
} as const;

export function defaultCompatOverrides(): CompatOverrides {
  return {
    allow_mp4_audio_aac_fallback: false,
    allow_mp4_sub_mov_text_fallback: false,
    omit_incompatible_tracks: false,
    selected_video_stream: null,
    allow_deinterlace: false,
    allow_pix_fmt_convert: false,
    allow_hdr_encode: false,
    tonemap_hdr_to_sdr: false,
    force_override_gates: false,
  };
}

export function normalizeCompatOverrides(ov?: Partial<CompatOverrides> | null): CompatOverrides {
  return {
    allow_mp4_audio_aac_fallback: Boolean(ov?.allow_mp4_audio_aac_fallback),
    allow_mp4_sub_mov_text_fallback: Boolean(ov?.allow_mp4_sub_mov_text_fallback),
    omit_incompatible_tracks: Boolean(ov?.omit_incompatible_tracks),
    selected_video_stream: ov?.selected_video_stream ?? null,
    allow_deinterlace: Boolean(ov?.allow_deinterlace),
    allow_pix_fmt_convert: Boolean(ov?.allow_pix_fmt_convert),
    allow_hdr_encode: Boolean(ov?.allow_hdr_encode),
    tonemap_hdr_to_sdr: Boolean(ov?.tonemap_hdr_to_sdr),
    force_override_gates: Boolean(ov?.force_override_gates),
  };
}

export function mergeCompatOverrides(
  base?: Partial<CompatOverrides> | null,
  jobOv?: Partial<CompatOverrides> | null,
): CompatOverrides {
  const a = normalizeCompatOverrides(base);
  const b = normalizeCompatOverrides(jobOv);
  let allow_hdr_encode = a.allow_hdr_encode;
  let tonemap_hdr_to_sdr = a.tonemap_hdr_to_sdr;
  if (b.tonemap_hdr_to_sdr) {
    allow_hdr_encode = false;
    tonemap_hdr_to_sdr = true;
  } else if (b.allow_hdr_encode) {
    allow_hdr_encode = true;
    tonemap_hdr_to_sdr = false;
  }
  return {
    allow_mp4_audio_aac_fallback: a.allow_mp4_audio_aac_fallback || b.allow_mp4_audio_aac_fallback,
    allow_mp4_sub_mov_text_fallback: a.allow_mp4_sub_mov_text_fallback || b.allow_mp4_sub_mov_text_fallback,
    omit_incompatible_tracks: a.omit_incompatible_tracks || b.omit_incompatible_tracks,
    selected_video_stream: b.selected_video_stream ?? a.selected_video_stream,
    allow_deinterlace: a.allow_deinterlace || b.allow_deinterlace,
    allow_pix_fmt_convert: a.allow_pix_fmt_convert || b.allow_pix_fmt_convert,
    allow_hdr_encode,
    tonemap_hdr_to_sdr,
    force_override_gates: a.force_override_gates || b.force_override_gates,
  };
}

export function compatOverridesEqual(
  a?: Partial<CompatOverrides> | null,
  b?: Partial<CompatOverrides> | null,
): boolean {
  const x = normalizeCompatOverrides(a);
  const y = normalizeCompatOverrides(b);
  return x.allow_mp4_audio_aac_fallback === y.allow_mp4_audio_aac_fallback
    && x.allow_mp4_sub_mov_text_fallback === y.allow_mp4_sub_mov_text_fallback
    && x.omit_incompatible_tracks === y.omit_incompatible_tracks
    && x.selected_video_stream === y.selected_video_stream
    && x.allow_deinterlace === y.allow_deinterlace
    && x.allow_pix_fmt_convert === y.allow_pix_fmt_convert
    && x.allow_hdr_encode === y.allow_hdr_encode
    && x.tonemap_hdr_to_sdr === y.tonemap_hdr_to_sdr
    && x.force_override_gates === y.force_override_gates;
}

export function isDefaultCompatOverrides(ov?: Partial<CompatOverrides> | null): boolean {
  return compatOverridesEqual(ov, defaultCompatOverrides());
}

export function isCustomRecipe(recipe: EncodeRecipe) {
  if (recipe.family === "remux") {
    return Boolean(recipe.custom_flags?.trim())
      || Boolean(recipe.tolerant_decode)
      || !isDefaultCompatOverrides(recipe.compat_overrides);
  }
  const [crf, effort] = defaults[recipe.variant][recipe.codec];
  return recipe.crf !== crf || recipe.effort !== effort
    || Boolean(recipe.tune) || !recipe.ten_bit || Boolean(recipe.aq_mode)
    || (recipe.film_grain ?? 0) > 0 || (recipe.hevc_denoise ?? 0) > 0
    || (recipe.denoise_filter ?? "off") !== "off"
    || (recipe.video_transform ?? "none") !== "none"
    || (recipe.max_height ?? 0) > 0
    || Boolean(recipe.custom_flags?.trim()) || Boolean(recipe.tolerant_decode)
    || !isDefaultCompatOverrides(recipe.compat_overrides);
}

export function applyCodecDefaults(recipe: EncodeRecipe) {
  if (recipe.family === "remux") {
    recipe.crf = 0;
    recipe.effort = "none";
    recipe.tune = null;
    recipe.ten_bit = false;
    recipe.aq_mode = null;
    recipe.film_grain = null;
    recipe.film_grain_denoise = true;
    recipe.hevc_denoise = null;
    recipe.denoise_filter = "off";
    recipe.video_transform = "none";
    recipe.max_height = null;
  } else {
    [recipe.crf, recipe.effort] = defaults[recipe.variant][recipe.codec];
    recipe.ten_bit = true;
    if (recipe.codec === "av1") {
      recipe.tune = null;
      recipe.aq_mode = null;
      recipe.hevc_denoise = null;
    } else {
      recipe.film_grain = null;
      recipe.film_grain_denoise = true;
    }
  }
  recipe.is_custom = isCustomRecipe(recipe);
}

export function recipesMatchExactly(a: EncodeRecipe, b: EncodeRecipe): boolean {
  const normStr = (s: string | null | undefined) => (s ?? "").trim();
  if (
    a.family !== b.family
    || a.container !== b.container
    || Boolean(a.tolerant_decode) !== Boolean(b.tolerant_decode)
    || !compatOverridesEqual(a.compat_overrides, b.compat_overrides)
    || normStr(a.custom_flags) !== normStr(b.custom_flags)
  ) {
    return false;
  }
  if (a.family === "remux") return true;
  if (
    a.codec !== b.codec
    || a.crf !== b.crf
    || a.effort.trim().toLowerCase() !== b.effort.trim().toLowerCase()
    || Boolean(a.ten_bit) !== Boolean(b.ten_bit)
    || (a.denoise_filter ?? "off") !== (b.denoise_filter ?? "off")
    || (a.video_transform ?? "none") !== (b.video_transform ?? "none")
    || ((a.max_height ?? 0) > 0 ? a.max_height : 0) !== ((b.max_height ?? 0) > 0 ? b.max_height : 0)
  ) {
    return false;
  }
  if (a.codec === "av1") {
    const g1 = (a.film_grain ?? 0) > 0 ? a.film_grain : 0;
    const g2 = (b.film_grain ?? 0) > 0 ? b.film_grain : 0;
    return g1 === g2 && (g1 === 0 || Boolean(a.film_grain_denoise) === Boolean(b.film_grain_denoise));
  }
  return normStr(a.tune) === normStr(b.tune)
    && ((a.aq_mode ?? 0) > 0 ? a.aq_mode : 0) === ((b.aq_mode ?? 0) > 0 ? b.aq_mode : 0)
    && ((a.hevc_denoise ?? 0) > 0 ? a.hevc_denoise : 0) === ((b.hevc_denoise ?? 0) > 0 ? b.hevc_denoise : 0);
}
