import type { EncodeRecipe } from "../app-domain";

const defaults = {
  best: { hevc: [17, "slower"], av1: [22, "3"] },
  balanced: { hevc: [20, "slow"], av1: [27, "5"] },
} as const;

export function isCustomRecipe(recipe: EncodeRecipe) {
  if (recipe.family === "remux") return Boolean(recipe.custom_flags?.trim()) || Boolean(recipe.tolerant_decode);
  const [crf, effort] = defaults[recipe.variant][recipe.codec];
  return recipe.crf !== crf || recipe.effort !== effort
    || Boolean(recipe.tune) || !recipe.ten_bit || Boolean(recipe.aq_mode)
    || (recipe.film_grain ?? 0) > 0 || (recipe.hevc_denoise ?? 0) > 0
    || (recipe.denoise_filter ?? "off") !== "off"
    || (recipe.video_transform ?? "none") !== "none"
    || (recipe.max_height ?? 0) > 0
    || Boolean(recipe.custom_flags?.trim()) || Boolean(recipe.tolerant_decode);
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
  if (a.family !== b.family || a.container !== b.container || Boolean(a.tolerant_decode) !== Boolean(b.tolerant_decode) || normStr(a.custom_flags) !== normStr(b.custom_flags)) {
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
