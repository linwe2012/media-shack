import type { EncodeRecipe } from "../app-domain";

const defaults = {
  best: { hevc: [17, "slower"], av1: [22, "3"] },
  balanced: { hevc: [20, "slow"], av1: [27, "5"] },
} as const;

export function isCustomRecipe(recipe: EncodeRecipe) {
  if (recipe.family === "remux") return Boolean(recipe.custom_flags?.trim());
  const [crf, effort] = defaults[recipe.variant][recipe.codec];
  return recipe.crf !== crf || recipe.effort !== effort
    || Boolean(recipe.tune) || !recipe.ten_bit || Boolean(recipe.aq_mode)
    || Boolean(recipe.custom_flags?.trim());
}

export function applyCodecDefaults(recipe: EncodeRecipe) {
  if (recipe.family === "remux") {
    recipe.crf = 0;
    recipe.effort = "none";
    recipe.tune = null;
    recipe.ten_bit = false;
    recipe.aq_mode = null;
  } else {
    [recipe.crf, recipe.effort] = defaults[recipe.variant][recipe.codec];
    recipe.ten_bit = true;
    if (recipe.codec === "av1") {
      recipe.tune = null;
      recipe.aq_mode = null;
    }
  }
  recipe.is_custom = isCustomRecipe(recipe);
}
