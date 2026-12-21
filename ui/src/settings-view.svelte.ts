// Local, fixed stacks only. Do not enumerate fonts or accept raw CSS from storage.
export const interfaceFonts = [
  { value: "inter", label: "Inter" },
  { value: "system", label: "System UI" },
  ...(typeof window !== "undefined" && !window.__MEDIA_SHACK_UI_TEST__
    ? [{ value: "arial", label: "Arial" }, { value: "verdana", label: "Verdana" }]
    : []),
];

export function interfaceFontKey(value: unknown): string {
  return interfaceFonts.find(font => font.value === value)?.value ?? "inter";
}

export interface SettingsUpdateCheck {
  current_version: string;
  latest_version: string;
  tag_name: string;
  update_available: boolean;
  release_name: string;
  release_notes: string;
  update_notes?: string[];
  html_url: string;
  published_at: string | null;
  asset_name: string | null;
  asset_url: string | null;
  asset_size: number | null;
  platform_label: string;
}

export interface SettingsUpdateProgress {
  downloaded_bytes: number;
  total_bytes: number | null;
  percent: number | null;
  status: string;
}

export interface SettingsLlmConfig {
  enabled: boolean;
  provider: string;
  endpoint_url: string;
  model_name: string;
  api_key: string | null;
}

export interface SettingsOcrDetection {
  id: string;
  file_key: string;
  path: string;
  raw_text: string;
  normalized_text: string;
  confidence: number;
  frequency: number;
  timestamp_secs: number;
  classification: string;
  review_status: string;
  suggested_creator_tag: string | null;
}

export type ThemeMode = 'auto' | 'dark' | 'light' | 'high-contrast';
export type WindowMaterialMode = 'opaque' | 'blur' | 'liquid_glass' | 'mica';
export type WindowGlassStyle = 'regular' | 'clear';
export type OcrEngineMode = 'auto' | 'rust_ai' | 'heuristic_only';

export interface SettingsOcrEngineStatus {
  mode: OcrEngineMode;
  active_engine: string;
  active_engine_label: string;
  rust_models_ready: boolean;
  rust_models_dir: string;
  rust_models_bytes: number;
}

export type VisionEngineMode = 'auto' | 'rust_ai' | 'fast_rust';

export interface SettingsVisionEngineStatus {
  mode: VisionEngineMode;
  active_engine: string;
  active_engine_label: string;
  rust_model_ready: boolean;
  rust_model_path: string;
  rust_model_bytes: number;
}

export type FaceEngineMode = 'ai_fast' | 'ai_quality' | 'classical';

export interface SettingsFaceEngineStatus {
  mode: FaceEngineMode;
  active_engine: string;
  active_engine_label: string;
  detector_ready: boolean;
  fast_models_ready: boolean;
  fast_models_bytes: number;
  quality_models_ready: boolean;
  quality_models_bytes: number;
  models_dir: string;
}

export interface TagSuggestionRecord {
  file_key: string;
  asset_id: string;
  path: string;
  filename: string;
  tag_name: string;
  score: number;
  reason: string;
  matched_examples: string[];
  signals: string[];
}

export interface SettingsCachePreferences {
  posters: boolean;
  inline_previews: boolean;
  storyboards: boolean;
  analysis_frames: boolean;
  file_hashes: boolean;
  encrypt_image_caches: boolean;
}

export interface SettingsCacheCategory {
  id: string;
  label: string;
  description: string;
  enabled: boolean | null;
  bytes: number;
  item_count: number;
  item_unit: string;
}

export interface SettingsCacheOverview {
  preferences: SettingsCachePreferences;
  categories: SettingsCacheCategory[];
  total_bytes: number;
  total_items: number;
}

export interface SettingsModelDownloadProgress {
  kind: string;
  file_label: string;
  file_index: number;
  file_count: number;
  downloaded_bytes: number;
  total_bytes: number | null;
  percent: number | null;
  active: boolean;
}

export interface ResourceStatusItem {
  id: string;
  name: string;
  description: string;
  category: 'required' | 'optional' | 'ai_model' | string;
  required: boolean;
  installed: boolean;
  version_or_detail: string | null;
  install_path: string | null;
  size_hint: string;
  source_label: string;
  supported_on_platform: boolean;
}

export interface ResourceCatalogStatus {
  platform_label: string;
  tools_bin_dir: string;
  missing_required_count: number;
  missing_optional_count: number;
  items: ResourceStatusItem[];
}

export interface ResourceDownloadOutcome {
  downloaded: string[];
  skipped_already_installed: string[];
  failed: Array<{ id: string; error: string }>;
  catalog: ResourceCatalogStatus;
}

// Commands can return Ok with per-item failures. The settings card and
// FFmpeg dialog must not turn a partial result into a success.
export function resourceReport(outcome: ResourceDownloadOutcome, force: boolean) {
  const { catalog, downloaded, failed } = outcome;
  const name = (id: string) => catalog.items.find((item) => item.id === id)?.name || id;
  const installed = downloaded.map(name).join(', ');
  const failures = failed.map(({ id, error }) => name(id) + ': ' + error).join('; ');
  return {
    resourceCatalog: catalog,
    resourceDownloadingId: null,
    resourceDownloadProgress: null,
    resourceDownloadError: failures
      ? (installed ? 'Installed ' + installed + '. ' : '') + 'Could not install ' + failures
      : null,
    // Installed badges already confirm a normal download. A forced
    // replacement has no before/after badge change.
    resourceDownloadMessage: !failures && force && installed ? 'Reinstalled ' + installed + '.' : null,
  };
}

export interface SettingsViewState {
  theme: ThemeMode;
  interfaceFont: string;
  accent: 'neutral' | 'amber' | 'sage' | 'custom';
  customHex: string;
  effectiveAccentHex: string;
  windowMaterial: WindowMaterialMode;
  windowGlassStyle: WindowGlassStyle;
  titlebarTransparency: number;
  bgTransparency: number;
  windowMaterialPlatform: string;
  windowMaterialMacosMajor: number | null;
  supportsBlur: boolean;
  supportsLiquidGlass: boolean;
  supportsMica: boolean;
  updateCheck: SettingsUpdateCheck | null;
  updateProgress: SettingsUpdateProgress | null;
  updateChecking: boolean;
  updateError: string | null;
  updateStatusMessage: string | null;
  updateDownloading: boolean;
  updateDownloadedPath: string | null;
  autoUpdateCheck: boolean;
  autoRetryInterrupted: boolean;
  autoResumeQueue: boolean;
  recoveryLoaded: boolean;
  recoverySaving: boolean;
  recoveryError: string | null;
  showStatusBar: boolean;
  showCpuUsage: boolean;
  showInlinePreview: boolean;
  previewMuted: boolean;
  confirmReplaceOriginal: boolean;
  confirmReplaceOriginalSessionMuted: boolean;
  confirmReplaceLarger: boolean;
  confirmReplaceLargerSessionMuted: boolean;
  replaceOriginalPermanentDelete: boolean;
  quitOnCloseWhenIdle: boolean;
  isDevBuild: boolean;
  devSandboxEnabled: boolean;
  tableFontSize: number;
  ffmpegSourceMode: 'auto' | 'managed' | 'custom';
  tools: { exiftool_path: string | null; par2_path: string | null };
  resourceCatalog: ResourceCatalogStatus | null;
  resourceDownloadingId: string | null;
  resourceDownloadError: string | null;
  resourceDownloadMessage: string | null;
  resourceDownloadProgress: SettingsModelDownloadProgress | null;
  ocrEngine: SettingsOcrEngineStatus | null;
  ocrDownloading: boolean;
  ocrDownloadError: string | null;
  ocrDownloadProgress: SettingsModelDownloadProgress | null;
  visionEngine: SettingsVisionEngineStatus | null;
  visionDownloading: boolean;
  visionDownloadError: string | null;
  visionDownloadProgress: SettingsModelDownloadProgress | null;
  faceEngine: SettingsFaceEngineStatus | null;
  faceDownloading: boolean;
  faceDownloadError: string | null;
  faceDownloadProgress: SettingsModelDownloadProgress | null;
  facesEnabled: boolean;
  llm: SettingsLlmConfig;
  llmLoaded: boolean;
  llmSaving: boolean;
  llmError: string | null;
  aliasSaving: boolean;
  ocrReviewBusy: boolean;
  ocrReviewProgress: string;
  ocrReviewStoppable: boolean;
  ocrReviewError: string | null;
  ocr: SettingsOcrDetection[];
  aliasCount: number;
  cacheOverview: SettingsCacheOverview | null;
  cacheLoading: boolean;
  cacheBusyId: string | null;
  cacheMessage: string | null;
  encryptionError: string | null;
}

export const settingsView = $state<SettingsViewState>({
  theme: 'auto',
  interfaceFont: 'inter',
  accent: 'sage',
  customHex: '#3B82F6',
  effectiveAccentHex: '#5FA78E',
  windowMaterial: 'opaque',
  windowGlassStyle: 'regular',
  titlebarTransparency: 65,
  bgTransparency: 25,
  windowMaterialPlatform: '',
  windowMaterialMacosMajor: null,
  supportsBlur: false,
  supportsLiquidGlass: false,
  supportsMica: false,
  updateCheck: null,
  updateProgress: null,
  updateChecking: false,
  updateError: null,
  updateStatusMessage: null,
  updateDownloading: false,
  updateDownloadedPath: null,
  autoUpdateCheck: true,
  autoRetryInterrupted: false,
  autoResumeQueue: false,
  recoveryLoaded: false,
  recoverySaving: false,
  recoveryError: null,
  showStatusBar: true,
  showCpuUsage: false,
  showInlinePreview: true,
  previewMuted: false,
  confirmReplaceOriginal: false,
  confirmReplaceOriginalSessionMuted: false,
  confirmReplaceLarger: false,
  confirmReplaceLargerSessionMuted: false,
  replaceOriginalPermanentDelete: false,
  quitOnCloseWhenIdle: true,
  isDevBuild: false,
  devSandboxEnabled: false,
  tableFontSize: 11,
  ffmpegSourceMode: 'auto',
  tools: { exiftool_path: null, par2_path: null },
  resourceCatalog: null,
  resourceDownloadingId: null,
  resourceDownloadError: null,
  resourceDownloadMessage: null,
  resourceDownloadProgress: null,
  ocrEngine: null,
  ocrDownloading: false,
  ocrDownloadError: null,
  ocrDownloadProgress: null,
  visionEngine: null,
  visionDownloading: false,
  visionDownloadError: null,
  visionDownloadProgress: null,
  faceEngine: null,
  faceDownloading: false,
  faceDownloadError: null,
  faceDownloadProgress: null,
  facesEnabled: false,
  llm: { enabled: false, provider: 'ollama', endpoint_url: '', model_name: '', api_key: null },
  llmLoaded: false,
  llmSaving: false,
  llmError: null,
  aliasSaving: false,
  ocrReviewBusy: false,
  ocrReviewProgress: '',
  ocrReviewStoppable: false,
  ocrReviewError: null,
  ocr: [],
  aliasCount: 0,
  cacheOverview: null,
  cacheLoading: false,
  cacheBusyId: null,
  cacheMessage: null,
  encryptionError: null,
});

export function updateSettingsView(patch: Partial<SettingsViewState>): void {
  Object.assign(settingsView, patch);
}
