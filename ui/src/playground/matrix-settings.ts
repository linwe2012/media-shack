import type { EncodeRecipe } from "../app-domain";
import {
  axisOptions,
  PLAYGROUND_CRF,
  parseAxisValues,
  type PlaygroundAxisKind,
  type PlaygroundCodecMatrix,
} from "./playground-workspace.svelte";

export type MatrixCodec = EncodeRecipe["codec"];
export type MatrixSettingKind = Exclude<PlaygroundAxisKind, "codec">;
export type MatrixSettingDraft = {
  parameterized: boolean;
  fixed: string;
  values: string;
};
export type MatrixSettingsDraft = Partial<Record<MatrixCodec, Partial<Record<MatrixSettingKind, MatrixSettingDraft>>>>;

export function isSharedMatrixSetting(kind: MatrixSettingKind): boolean {
  return kind === "container" || kind === "ten_bit";
}

export function matrixSettingOptions(codec: MatrixCodec) {
  return axisOptions(codec, false).flatMap((option) =>
    option.kind === "codec" ? [] : [{ ...option, kind: option.kind as MatrixSettingKind }]);
}

export function recipeForEncoder(preset: EncodeRecipe, codec: MatrixCodec): EncodeRecipe {
  if (preset.codec === codec) return preset;
  // Preserve all shared preset fields; initialize only encoder-specific values.
  // These values are visible and editable before any run is admitted.
  return {
    ...preset,
    codec,
    crf: PLAYGROUND_CRF[codec].baseline,
    effort: codec === "hevc" ? "slow" : "5",
    aq_mode: null,
    tune: null,
    hevc_denoise: null,
    film_grain: null,
    film_grain_denoise: false,
  };
}

export function fixedRecipeValue(recipe: EncodeRecipe, kind: MatrixSettingKind): string {
  switch (kind) {
    case "crf": return String(recipe.crf);
    case "effort": return recipe.effort;
    case "ten_bit": return recipe.ten_bit ? "10-bit" : "8-bit";
    case "denoise_filter": return recipe.denoise_filter ?? "off";
    case "film_grain": return String(recipe.film_grain ?? 0);
    case "grain_denoise": return recipe.film_grain_denoise ? "on" : "off";
    case "hevc_denoise": return String(recipe.hevc_denoise ?? 0);
    case "hevc_aq": return recipe.aq_mode == null ? "encoder default" : String(recipe.aq_mode);
    case "hevc_tune": return recipe.tune ?? "off";
    case "max_height": return recipe.max_height == null ? "orig" : String(recipe.max_height);
    case "container": return recipe.container;
  }
}

export function matrixSetting(
  preset: EncodeRecipe, codec: MatrixCodec, kind: MatrixSettingKind, drafts: MatrixSettingsDraft,
): MatrixSettingDraft {
  const option = matrixSettingOptions(codec).find((candidate) => candidate.kind === kind);
  const scope = isSharedMatrixSetting(kind) ? "hevc" : codec;
  return drafts[scope]?.[kind] ?? {
    parameterized: false,
    fixed: fixedRecipeValue(recipeForEncoder(preset, codec), kind),
    values: option?.defaultValues.join(", ") ?? "",
  };
}

export function buildCodecMatrices(
  preset: EncodeRecipe, codecs: readonly MatrixCodec[], drafts: MatrixSettingsDraft,
): PlaygroundCodecMatrix[] {
  return codecs.map((codec) => {
    const base_recipe = recipeForEncoder(preset, codec);
    const fixed: PlaygroundCodecMatrix["fixed"] = [];
    const axes: PlaygroundCodecMatrix["axes"] = [];
    for (const { kind } of matrixSettingOptions(codec)) {
      const draft = matrixSetting(preset, codec, kind, drafts);
      if (draft.parameterized) axes.push({ kind, values: parseAxisValues(draft.values) });
      else if (draft.fixed.trim() !== fixedRecipeValue(base_recipe, kind)) fixed.push({ kind, value: draft.fixed });
    }
    return { base_recipe, fixed, axes };
  });
}

export function matrixQualityError(groups: readonly PlaygroundCodecMatrix[]): string | null {
  for (const group of groups) {
    const quality = PLAYGROUND_CRF[group.base_recipe.codec];
    const fixed = group.fixed.find(({ kind }) => kind === "crf");
    const axis = group.axes.find(({ kind }) => kind === "crf");
    const values = axis ? axis.values : [fixed?.value ?? String(group.base_recipe.crf)];
    if (!values.length || values.some(value => !/^\d+$/.test(value.trim()) || Number(value) < quality.min || Number(value) > quality.max)) {
      return `${quality.label} CRF: enter whole numbers from ${quality.min} to ${quality.max}.`;
    }
  }
  return null;
}

export function matrixSize(groups: readonly PlaygroundCodecMatrix[]): number {
  return groups.reduce((total, group) =>
    total + group.axes.reduce((count, axis) => count * axis.values.length, 1), 0);
}
