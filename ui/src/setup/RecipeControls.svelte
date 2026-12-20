<script lang="ts">
  import type { CompatOverrides, EncodeRecipe, NamedPreset } from '../app-domain';
  import { applyCodecDefaults, normalizeCompatOverrides, recipesMatchExactly } from './recipe';
  import SwitchRow from '../components/SwitchRow.svelte';
  import SegmentedControl from '../components/SegmentedControl.svelte';
  import denoiseHelp from '../../../docs/ui/denoise-help.json';

  interface Props {
    recipe: EncodeRecipe;
    compatOverrides?: Partial<CompatOverrides> | null;
    presets?: NamedPreset[];
    idPrefix?: string;
    includeHiddenSelects?: boolean;
    layout?: 'sidebar' | 'settings-cards';
    collapsedSections?: Record<string, boolean>;
    onToggleSection?: (sectionKey: string) => void;
    onUpdateRecipe: (mutate: (r: EncodeRecipe) => void) => void;
    onUpdateCompat?: (mutate: (ov: CompatOverrides) => void) => void;
    onChoosePreset?: (presetId: string) => void;
    onSavePreset?: () => void;
    onDeletePreset?: (presetId: string) => void;
    onAnimePreset?: () => void;
  }

  let {
    recipe,
    compatOverrides = null,
    presets = [],
    idPrefix = '',
    includeHiddenSelects = false,
    layout = 'sidebar',
    collapsedSections = {},
    onToggleSection,
    onUpdateRecipe,
    onUpdateCompat,
    onChoosePreset,
    onSavePreset,
    onDeletePreset,
    onAnimePreset,
  }: Props = $props();

  const av1 = $derived(recipe.codec === 'av1');
  const crfMax = $derived(av1 ? 63 : 51);
  const compat = $derived(normalizeCompatOverrides(compatOverrides ?? recipe.compat_overrides));
  const hdrMode = $derived(
    compat.tonemap_hdr_to_sdr ? 'sdr' : compat.allow_hdr_encode ? 'hdr' : 'gate'
  );
  const efforts = $derived(av1
    ? [
        { key: '6', label: 'P6', title: 'Fastest AV1 encode, larger files' },
        { key: '5', label: 'P5', title: 'Balanced encode speed and file size' },
        { key: '4', label: 'P4', title: 'Smaller files, slower encode' },
        { key: '3', label: 'P3', title: 'Maximum savings for overnight batches' },
      ]
    : [
        { key: 'medium', label: 'Medium', title: 'Fastest HEVC encode, larger files' },
        { key: 'slow', label: 'Slow', title: 'Balanced encode speed and file size' },
        { key: 'slower', label: 'Slower', title: 'Smaller files for overnight batches' },
        { key: 'veryslow', label: 'Veryslow', title: 'Maximum savings at very slow speed' },
      ]);

  const matchedPreset = $derived.by(() => {
    if (!presets.length) return null;
    const effective: EncodeRecipe = { ...recipe, compat_overrides: compat };
    // Do not silently switch presets (or deletion targets) when an edit
    // happens to match a different saved recipe.
    if (recipe.preset_name) {
      const source = presets.find((preset) => preset.name === recipe.preset_name);
      return source && recipesMatchExactly(effective, source.recipe) ? source : null;
    }
    return presets.find((preset) => recipesMatchExactly(effective, preset.recipe)) ?? null;
  });
  const selectedNamedPreset = $derived(matchedPreset?.id ?? '');

  // Concise summaries shown in foldable card headers
  const presetsSummary = $derived(
    matchedPreset
      ? matchedPreset.name
      : recipe.preset_name
        ? `${recipe.preset_name} (modified)`
        : 'Custom'
  );
  const effortLabel = $derived(
    efforts.find((e) => e.key === recipe.effort)?.label ?? recipe.effort
  );
  const formatSummary = $derived(
    recipe.family === 'remux'
      ? `Remux · ${recipe.container.toUpperCase()}`
      : `${av1 ? 'AV1' : 'HEVC'} · ${recipe.container.toUpperCase()} · CRF ${recipe.crf} · ${effortLabel}`
  );
  const processingSummary = $derived.by(() => {
    const parts: string[] = [];
    parts.push((recipe.max_height ?? 0) > 0 ? `${recipe.max_height}p` : 'Original');
    const trMap: Record<string, string> = {
      rotate_90_cw: '90° CW',
      rotate_180: '180°',
      rotate_90_ccw: '90° CCW',
      flip_horizontal: 'Flip H',
      flip_vertical: 'Flip V',
    };
    const tr = recipe.video_transform ?? 'none';
    if (tr !== 'none' && trMap[tr]) parts.push(trMap[tr]);
    if (av1) {
      if ((recipe.film_grain ?? 0) > 0) parts.push(`FGS ${recipe.film_grain}`);
    } else {
      if (recipe.tune) parts.push(`Tune: ${recipe.tune}`);
      if ((recipe.hevc_denoise ?? 0) > 0) parts.push(`NR ${recipe.hevc_denoise}`);
    }
    const denMap: Record<string, string> = {
      temporal: 'Denoise: Temporal',
      chroma_speckles: 'Denoise: Chroma',
      general: 'Denoise: General',
    };
    const den = recipe.denoise_filter ?? 'off';
    if (den !== 'off' && denMap[den]) parts.push(denMap[den]);
    return parts.join(' · ');
  });
  const advancedSummary = $derived.by(() => {
    const parts: string[] = [];
    if (recipe.family !== 'remux') {
      parts.push((recipe.ten_bit ?? true) ? '10-bit' : '8-bit');
      if (recipe.tolerant_decode) parts.push('Tolerant');
      if (recipe.custom_flags?.trim()) parts.push('Flags');
    }
    if (compat.force_override_gates) {
      parts.push('Override All Gates');
    } else {
      const activeGates: string[] = [];
      if (recipe.family !== 'remux') {
        if (compat.allow_deinterlace) activeGates.push('Deint');
        if (compat.allow_pix_fmt_convert) activeGates.push('4:2:0');
        if (compat.tonemap_hdr_to_sdr) activeGates.push('HDR→SDR');
        else if (compat.allow_hdr_encode) activeGates.push('Allow HDR');
      }
      if (recipe.container === 'mp4') {
        if (compat.allow_mp4_audio_aac_fallback) activeGates.push('AAC');
        if (compat.allow_mp4_sub_mov_text_fallback) activeGates.push('Subs');
        if (compat.omit_incompatible_tracks) activeGates.push('Omit');
      }
      parts.push(activeGates.length > 0 ? activeGates.join(', ') : 'Default gates');
    }
    return parts.join(' · ');
  });

  let localCollapsed = $state<Record<string, boolean>>({});
  function isSectionCollapsed(key: string): boolean {
    if (onToggleSection) return Boolean(collapsedSections[key]);
    return Boolean(localCollapsed[key]);
  }
  function toggleSection(key: string) {
    if (onToggleSection) {
      onToggleSection(key);
    } else {
      localCollapsed[key] = !localCollapsed[key];
    }
  }

  let help = $state<Record<string, boolean>>({});

  let modalCards = $state<HTMLElement>();
  let modalHelpButton = $state<HTMLButtonElement | null>(null);
  function toggleModalHelp(key: string, event: MouseEvent) {
    const open = !help[key];
    help = open ? { [key]: true } : {};
    modalHelpButton = open && event.currentTarget instanceof HTMLButtonElement ? event.currentTarget : null;
  }
  $effect(() => {
    const dialog = modalCards?.closest('#modal-root');
    if (!dialog) return;
    // Capture before the dialog's Escape-to-dismiss handler, even when the
    // user has moved keyboard focus from the help button to the footer.
    function closeHelp(event: Event) {
      if (!(event instanceof KeyboardEvent) || event.key !== 'Escape' || !modalHelpButton) return;
      const button = modalHelpButton;
      help = {};
      modalHelpButton = null;
      if (!button.isConnected || button.getClientRects().length === 0) return;
      event.preventDefault();
      event.stopPropagation();
      button.focus({ preventScroll: true });
    }
    dialog.addEventListener('keydown', closeHelp, true);
    return () => dialog.removeEventListener('keydown', closeHelp, true);
  });

  let crfDraft = $state(20);
  let crfEditing = $state(false);
  let lastSyncedCrf = $state<number | null>(null);
  $effect(() => {
    const nextCrf = recipe.crf ?? 20;
    if (!crfEditing && nextCrf !== lastSyncedCrf) {
      crfDraft = nextCrf;
      lastSyncedCrf = nextCrf;
    }
  });

  let filmGrainDraft = $state(0);
  let filmGrainEditing = $state(false);
  let lastSyncedFilmGrain = $state<number | null>(null);
  $effect(() => {
    const nextFg = recipe.film_grain ?? 0;
    if (!filmGrainEditing && nextFg !== lastSyncedFilmGrain) {
      filmGrainDraft = nextFg;
      lastSyncedFilmGrain = nextFg;
    }
  });

  const id = (base: string) => (idPrefix ? `${idPrefix}${base}` : base);

  function setRecipe<K extends keyof EncodeRecipe>(key: K, value: EncodeRecipe[K]) {
    onUpdateRecipe((r) => {
      r[key] = value;
      if (key === 'family' || key === 'codec' || key === 'variant') applyCodecDefaults(r);
    });
  }

  function commitCrf(value: string) {
    const crf = Math.min(crfMax, Math.max(0, Number(value) || 0));
    crfEditing = false;
    crfDraft = crf;
    lastSyncedCrf = crf;
    setRecipe('crf', crf);
  }

  function setCompat(change: (ov: CompatOverrides) => void) {
    if (onUpdateCompat) {
      onUpdateCompat(change);
      return;
    }
    onUpdateRecipe((r) => {
      const ov = normalizeCompatOverrides(r.compat_overrides);
      change(ov);
      r.compat_overrides = ov;
    });
  }

  function setFilmGrain(value: number) {
    const clamped = Math.min(50, Math.max(0, Math.round(value) || 0));
    filmGrainEditing = false;
    filmGrainDraft = clamped;
    lastSyncedFilmGrain = clamped;
    onUpdateRecipe((r) => {
      r.film_grain = clamped > 0 ? clamped : null;
      if (r.film_grain_denoise === undefined) r.film_grain_denoise = true;
    });
  }

  function setHevcDenoise(value: number) {
    const clamped = Math.min(2000, Math.max(0, Math.round(value) || 0));
    onUpdateRecipe((r) => {
      r.hevc_denoise = clamped > 0 ? clamped : null;
    });
  }

  function handleAnimePreset() {
    if (onAnimePreset) {
      onAnimePreset();
      return;
    }
    onUpdateRecipe((r) => {
      r.codec = 'hevc';
      r.tune = 'animation';
      r.ten_bit = true;
      r.aq_mode = 3;
      if (r.crf > 21) r.crf = 19;
    });
  }

  const QUICK_CUSTOM_FLAGS: ReadonlyArray<{ label: string; flag: string }> = [
    { label: '1080p', flag: '-vf "scale=-2:1080"' },
    { label: 'Deblock', flag: '-x265-params "deblock=-1,-1"' },
    { label: '128k AAC', flag: '-c:a aac -b:a 128k' },
  ];

  const COMMON_CUSTOM_FLAGS: ReadonlyArray<{ label: string; flag: string }> = [
    { label: 'Scale to 1080p', flag: '-vf "scale=-2:1080"' },
    { label: 'Scale to 720p', flag: '-vf "scale=-2:720"' },
    { label: 'Cap FPS at 30', flag: '-vf "fps=30"' },
    { label: 'Deinterlace (yadif)', flag: '-vf "yadif"' },
    { label: 'Audio: 128k AAC', flag: '-c:a aac -b:a 128k' },
    { label: 'Audio: 192k AAC', flag: '-c:a aac -b:a 192k' },
    { label: 'Audio: 128k Opus', flag: '-c:a libopus -b:a 128k' },
    { label: 'Downmix Stereo', flag: '-ac 2' },
    { label: 'Strip Audio', flag: '-an' },
    { label: 'Strip Subtitles', flag: '-sn' },
    { label: 'Strip Metadata', flag: '-map_metadata -1' },
    { label: 'HEVC Deblock (-1,-1)', flag: '-x265-params "deblock=-1,-1"' },
    { label: 'Keyframes every 2s (60f)', flag: '-g 60' },
    { label: 'Limit CPU Threads (4)', flag: '-threads 4' },
  ];

  function hasCustomFlag(flag: string): boolean {
    return Boolean(recipe.custom_flags && recipe.custom_flags.includes(flag));
  }

  function toggleCustomFlag(flag: string) {
    const cur = (recipe.custom_flags ?? '').trim();
    const next = cur.includes(flag)
      ? cur.replace(flag, '').replace(/\s+/g, ' ').trim()
      : (cur ? `${cur} ${flag}` : flag);
    setRecipe('custom_flags', next || null);
  }
</script>

{#snippet crfHelpBox()}
  <div id={id('help-crf-box')} class="help-tip-box" class:hidden={!help['crf']}>
    {#if av1}
      <div class="help-guide-intro"><strong>AV1 (SVT-AV1) CRF Guide:</strong> Lower = higher quality &amp; larger file. Start at <strong>27</strong> for most libraries.</div>
      <div class="help-guide-list">
        <div class="help-guide-card">
          <div class="help-guide-head"><span class="help-guide-title">Archival</span><span class="help-guide-value">20 – 24</span></div>
          <div class="help-guide-desc">Visually transparent detail for master copies and high-detail cinema (start at <strong>22</strong>).</div>
        </div>
        <div class="help-guide-card">
          <div class="help-guide-head"><span class="help-guide-title">Balanced (Recommended)</span><span class="help-guide-value">25 – 29</span></div>
          <div class="help-guide-desc">Best everyday trade-off: sharp detail with 40–65% smaller files (start at <strong>27</strong>).</div>
        </div>
        <div class="help-guide-card">
          <div class="help-guide-head"><span class="help-guide-title">Compact</span><span class="help-guide-value">30 – 34</span></div>
          <div class="help-guide-desc">Maximum space savings for casual viewing, web clips, or talks (start at <strong>32</strong>).</div>
        </div>
      </div>
    {:else}
      <div class="help-guide-intro"><strong>HEVC (x265) CRF Guide:</strong> Lower = higher quality &amp; larger file. Start at <strong>20</strong> for most libraries.</div>
      <div class="help-guide-list">
        <div class="help-guide-card">
          <div class="help-guide-head"><span class="help-guide-title">Archival</span><span class="help-guide-value">16 – 18</span></div>
          <div class="help-guide-desc">Near-lossless detail for master archives and fine texture (start at <strong>18</strong>).</div>
        </div>
        <div class="help-guide-card">
          <div class="help-guide-head"><span class="help-guide-title">Balanced (Recommended)</span><span class="help-guide-value">19 – 21</span></div>
          <div class="help-guide-desc">Sharp everyday quality with strong compression (start at <strong>20</strong>).</div>
        </div>
        <div class="help-guide-card">
          <div class="help-guide-head"><span class="help-guide-title">Compact</span><span class="help-guide-value">22 – 24</span></div>
          <div class="help-guide-desc">Smaller files for mobile, talks, or tight storage (start at <strong>23</strong>).</div>
        </div>
      </div>
    {/if}
    <div class="help-guide-note">Tip: Test a 10-second dark or detailed scene in Playground if unsure between two numbers.</div>
  </div>
{/snippet}

{#snippet effortHelpBox()}
  <div id={id('help-effort-box')} class="help-tip-box" class:hidden={!help['effort']}>
    <div class="help-guide-intro"><strong>Encoding Effort:</strong> At the same CRF, higher effort spends more CPU time for a smaller file. Start at <strong>{av1 ? 'P5 (Balanced)' : 'Slow (Balanced)'}</strong>.</div>
    <div class="help-guide-list">
      {#if av1}
        <div class="help-guide-card">
          <div class="help-guide-head"><span class="help-guide-title">Fast</span><span class="help-guide-value">P6</span></div>
          <div class="help-guide-desc">Quick previews and huge backlogs; slightly larger files.</div>
        </div>
        <div class="help-guide-card">
          <div class="help-guide-head"><span class="help-guide-title">Balanced (Recommended)</span><span class="help-guide-value">P5</span></div>
          <div class="help-guide-desc">Best speed-to-size ratio for everyday libraries.</div>
        </div>
        <div class="help-guide-card">
          <div class="help-guide-head"><span class="help-guide-title">High</span><span class="help-guide-value">P4</span></div>
          <div class="help-guide-desc">Noticeably smaller files (~2× slower than P5); great for overnight queues.</div>
        </div>
        <div class="help-guide-card">
          <div class="help-guide-head"><span class="help-guide-title">Max</span><span class="help-guide-value">P3</span></div>
          <div class="help-guide-desc">Maximum archival compression; diminishing returns vs. P4 (very slow).</div>
        </div>
      {:else}
        <div class="help-guide-card">
          <div class="help-guide-head"><span class="help-guide-title">Fast</span><span class="help-guide-value">Medium</span></div>
          <div class="help-guide-desc">Quick encodes and testing; baseline file size.</div>
        </div>
        <div class="help-guide-card">
          <div class="help-guide-head"><span class="help-guide-title">Balanced (Recommended)</span><span class="help-guide-value">Slow</span></div>
          <div class="help-guide-desc">Best everyday trade-off of sharpness and file size.</div>
        </div>
        <div class="help-guide-card">
          <div class="help-guide-head"><span class="help-guide-title">High</span><span class="help-guide-value">Slower</span></div>
          <div class="help-guide-desc">Better dark-scene detail and smaller files (~2× slower than Slow).</div>
        </div>
        <div class="help-guide-card">
          <div class="help-guide-head"><span class="help-guide-title">Max</span><span class="help-guide-value">Veryslow</span></div>
          <div class="help-guide-desc">Marginal extra savings for long overnight archival runs.</div>
        </div>
      {/if}
    </div>
  </div>
{/snippet}

{#snippet maxResHelpBox()}
  <div id={id('help-max-res-box')} class="help-tip-box" class:hidden={!help['maxres']}>
    <div class="help-guide-intro"><strong>Max Resolution (Downsample only):</strong> Caps the short edge (handles portrait &amp; landscape) via Lanczos. Never upscales.</div>
    <div class="help-guide-list">
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">Original</span><span class="help-guide-value">Native</span></div>
        <div class="help-guide-desc">Keeps full source sharpness for archival libraries and 4K displays.</div>
      </div>
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">Full HD</span><span class="help-guide-value">1080p</span></div>
        <div class="help-guide-desc">Sweet spot for 4K phone/camera clips — cuts file size 50–70% while staying crisp.</div>
      </div>
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">Compact</span><span class="help-guide-value">720p / 480p</span></div>
        <div class="help-guide-desc">Maximum space savings for talking-head videos, lectures, or mobile viewing.</div>
      </div>
    </div>
  </div>
{/snippet}

{#snippet transformHelpBox()}
  <div id={id('help-transform-box')} class="help-tip-box" class:hidden={!help['transform']}>
    <strong>Rotate / Flip (<code>-vf</code>):</strong> Bakes orientation changes into encoded pixels and clears input rotation tags.
  </div>
{/snippet}

{#snippet tuneHelpBox()}
  <div id={id('help-tune-box')} class="help-tip-box" class:hidden={!help['tune']}>
    <div class="help-guide-intro"><strong>HEVC Fine-Tuning (libx265):</strong> Leave both on <strong>Default</strong> for normal live-action video.</div>
    <div class="help-guide-list">
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">Anime</span><span class="help-guide-value">-tune animation</span></div>
        <div class="help-guide-desc">Preserves flat cel colors, clean gradients, and crisp line art on 2D animation.</div>
      </div>
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">Film / Grain</span><span class="help-guide-value">-tune grain</span></div>
        <div class="help-guide-desc">Keeps organic 35mm film grain intact instead of smoothing it away.</div>
      </div>
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">Fast Decode</span><span class="help-guide-value">-tune fastdecode</span></div>
        <div class="help-guide-desc">Easier playback on older phones, TVs, or low-power devices (slightly larger file).</div>
      </div>
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">AQ 3: Dark / Flat</span><span class="help-guide-value">aq-mode=3</span></div>
        <div class="help-guide-desc">Gives extra bits to dark shadows and skies to prevent banding (great for anime &amp; night scenes).</div>
      </div>
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">AQ 1: Uniform</span><span class="help-guide-value">aq-mode=1</span></div>
        <div class="help-guide-desc">Even bit allocation across bright and dark areas; lower bitrate bias than AQ 3.</div>
      </div>
    </div>
  </div>
{/snippet}

{#snippet fgsHelpBox()}
  <div id={id('help-fgs-box')} class="help-tip-box" class:hidden={!help['fgs']}>
    <div class="help-guide-intro"><strong>How to pick a level:</strong> Pause on a dark shadow or flat wall, then play for 3 seconds. Match what you see below (start at <strong>8</strong> for modern movies or <strong>15</strong> for classic film; leave <strong>Off</strong> for anime &amp; clean digital).</div>
    <div class="help-guide-list">
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">Off</span><span class="help-guide-value">0</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Paused:</span><span class="help-guide-val">Clean digital image, flat anime cel colors, or crisp text</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Playing:</span><span class="help-guide-val">Smooth, stable surfaces with no film texture</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Best for:</span><span class="help-guide-val">Modern digital shoots, anime/animation, screen recordings, CGI</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Watch for:</span><span class="help-guide-val">None (keeps original image as-is)</span></div>
      </div>
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">Subtle</span><span class="help-guide-value">4 – 8</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Paused:</span><span class="help-guide-val">Very fine, subtle texture in shadows and skies</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Playing:</span><span class="help-guide-val">Light, organic shimmer without looking noisy</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Best for:</span><span class="help-guide-val">Modern cinema, DSLR/mirrorless clips, light digital ISO grain</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Watch for:</span><span class="help-guide-val">Slight smoothing of ultra-fine micro-texture if Denoise is ON</span></div>
      </div>
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">Standard Film</span><span class="help-guide-value">12 – 18</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Paused:</span><span class="help-guide-val">Noticeable fine film grain across faces, walls, and shadows</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Playing:</span><span class="help-guide-val">Classic movie/TV grain that eats bitrate if encoded raw</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Best for:</span><span class="help-guide-val">35mm film, Blu-ray movies, older DVD/TV captures</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Watch for:</span><span class="help-guide-val">Higher CPU time; can look slightly synthetic on very clean scenes</span></div>
      </div>
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">Heavy Vintage</span><span class="help-guide-value">25 – 40</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Paused:</span><span class="help-guide-val">Coarse, prominent vintage grain or heavy analog speckle</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Playing:</span><span class="help-guide-val">Thick, constantly dancing grain across the whole frame</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Best for:</span><span class="help-guide-val">16mm/vintage film, gritty 80s–90s movies, very grainy archives</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Watch for:</span><span class="help-guide-val">Looks overly gritty or washes out detail if set higher than source</span></div>
      </div>
    </div>
    <div class="help-guide-note"><strong>Denoise before encoding:</strong> Leave ON (<code>film-grain-denoise=1</code>) for max bitrate savings when Pre-Encode Denoise is Off. Auto-forces <code>film-grain-denoise=0</code> when Pre-Encode Denoise is active.</div>
  </div>
{/snippet}

{#snippet hevcNrHelpBox()}
  <div id={id('help-hevc-nr-box')} class="help-tip-box" class:hidden={!help['hevc_nr']}>
    <div class="help-guide-intro"><strong>H.265 Noise Reduction (<code>nr-inter / nr-intra</code>):</strong> Fast built-in libx265 DCT denoiser. Start at <strong>150 (Light)</strong> for mildly noisy clips.</div>
    <div class="help-guide-list">
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">Off</span><span class="help-guide-value">0</span></div>
        <div class="help-guide-desc">Clean digital footage, anime, or film grain you want to keep untouched.</div>
      </div>
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">Light (Recommended start)</span><span class="help-guide-value">150</span></div>
        <div class="help-guide-desc">Fine sensor noise or light grain; trims wasted bitrate without softening edges.</div>
      </div>
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">Medium</span><span class="help-guide-value">300</span></div>
        <div class="help-guide-desc">Noticeable low-light noise or older TV/DVD captures; calms background shimmer.</div>
      </div>
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">Strong</span><span class="help-guide-value">600</span></div>
        <div class="help-guide-desc">Heavy high-ISO snow or gritty analog footage; watch for softened skin/hair detail.</div>
      </div>
    </div>
    <div class="help-guide-note">Tip: Faster than Pre-Encode Denoise; use Pre-Encode Denoise instead for colored RGB speckles or crawling shimmer.</div>
  </div>
{/snippet}

{#snippet vfDenoiseHelpBox()}
  <div id={id('help-vf-denoise-box')} class="help-tip-box" class:hidden={!help['vf_denoise']}>
    {#if layout === 'settings-cards'}
      <table class="rc-denoise-comparison" aria-label="Compare pre-encode denoise options">
        <thead><tr><th scope="col">Option</th><th scope="col">What it does / When to use it</th><th scope="col">Trade-off</th></tr></thead>
        <tbody>
          {#each denoiseHelp.options as choice (choice.key)}
            <tr><th scope="row">{choice.label}{choice.key === 'off' ? ' (default)' : ''}</th><td>{choice.use}</td><td>{choice.tradeoff}</td></tr>
          {/each}
        </tbody>
      </table>
      <p class="rc-denoise-note">{denoiseHelp.note}</p>
    {:else}
    <div class="help-guide-intro"><strong>How to pick a mode:</strong> Pause on a dark or textured area, then play for 3 seconds. Runs before encoding and auto-forces AV1 <code>film-grain-denoise=0</code>.</div>
    <div class="help-guide-list">
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">Off</span><span class="help-guide-value">None</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Paused:</span><span class="help-guide-val">Clean, sharp</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Playing:</span><span class="help-guide-val">Stable textures</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Best for:</span><span class="help-guide-val">Modern crisp footage, VR videos, or film grain you want to keep</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Watch for:</span><span class="help-guide-val">None</span></div>
      </div>
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">Temporal</span><span class="help-guide-value">atadenoise</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Paused:</span><span class="help-guide-val">Clean and sharp (no obvious snow or color dots)</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Playing:</span><span class="help-guide-val">Surfaces crawl, shimmer, boil, or pulse frame-to-frame</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Best for:</span><span class="help-guide-val">Older digital videos, early H.264/WMV/DivX rips, jumping textures</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Watch for:</span><span class="help-guide-val">Slight ghosting on very fast motion if pushed too hard</span></div>
      </div>
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">Chroma Speckles</span><span class="help-guide-value">hqdn3d chroma</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Paused:</span><span class="help-guide-val">Red, green, or blue color blotches in shadows and flat walls</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Playing:</span><span class="help-guide-val">Moving colored confetti/static in dark scenes</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Best for:</span><span class="help-guide-val">High-ISO night/indoor clips, older phone or camera sensors</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Watch for:</span><span class="help-guide-val">Very slight color softening across tiny colored details</span></div>
      </div>
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">General</span><span class="help-guide-value">hqdn3d light</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Paused:</span><span class="help-guide-val">Visibly snowy, fuzzy, or messy across both brightness and color</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Playing:</span><span class="help-guide-val">Heavy all-over static and flicker</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Best for:</span><span class="help-guide-val">Old camcorders, VHS transfers, very rough low-light archives</span></div>
        <div class="help-guide-row"><span class="help-guide-key">Watch for:</span><span class="help-guide-val">Softens fine skin, hair, and fabric detail the most</span></div>
      </div>
    </div>
    {/if}
  </div>
{/snippet}

{#snippet tenBitHelpBox()}
  <div id={id('help-tenbit-box')} class="help-tip-box" class:hidden={!help['tenbit']}>
    <div class="help-guide-intro"><strong>10-bit Color Depth:</strong> Leave <strong>On</strong> unless targeting legacy hardware.</div>
    <div class="help-guide-list">
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">On (Recommended)</span><span class="help-guide-value">10-bit</span></div>
        <div class="help-guide-desc">Smoother skies, shadows, and gradients with less banding (<code>yuv420p10le</code>; ~15–25% slower).</div>
      </div>
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">Off</span><span class="help-guide-value">8-bit</span></div>
        <div class="help-guide-desc">Faster encodes (<code>yuv420p</code>) for very old TVs, consoles, or legacy players that can't decode 10-bit.</div>
      </div>
    </div>
  </div>
{/snippet}

{#snippet tolerantHelpBox()}
  <div id={id('help-tolerant-box')} class="help-tip-box" class:hidden={!help['tolerant']}>
    <div class="help-guide-intro"><strong>Tolerant Decode:</strong> Leave <strong>Off</strong> for normal files; turn <strong>On</strong> only when a damaged file fails mid-encode.</div>
    <div class="help-guide-list">
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">Off (Default)</span><span class="help-guide-value">Strict</span></div>
        <div class="help-guide-desc">Stops immediately on corrupt packets (<code>-xerror</code>) so broken sources are flagged instead of silently dropping frames.</div>
      </div>
      <div class="help-guide-card">
        <div class="help-guide-head"><span class="help-guide-title">On</span><span class="help-guide-value">Skip Corrupt</span></div>
        <div class="help-guide-desc">Conceals/skips damaged frames (<code>-err_detect ignore_err</code>) to rescue partial downloads or scratched rips.</div>
      </div>
    </div>
  </div>
{/snippet}

{#snippet customFlagsHelpBox()}
  <div id={id('help-custom-flags-box')} class="help-tip-box" class:hidden={!help['custom_flags']}>
    <strong>Custom FFmpeg Output Flags:</strong> Appended to the FFmpeg output command and saved with presets/profiles.
  </div>
{/snippet}

{#snippet compatHelpBox()}
  <div id={id('help-compat-box')} class="help-tip-box" class:hidden={!help['compat']}>
    <strong>Gated Video &amp; Compatibility:</strong> Saved with the recipe. To update existing waiting jobs, use Apply. Fallbacks may select the first video, deinterlace, change pixel format, or convert or omit tracks. Missing video and safety checks still require attention.<br>• <strong>Filter order:</strong> <code>bwdif</code> deinterlace always runs <strong>first</strong>, before max-resolution scaling, HDR→SDR tonemapping, pre-encode denoise, and rotate/flip.
  </div>
{/snippet}

{#if includeHiddenSelects}
  <select id="sel-family" class="hidden" value={recipe.family}><option value="archive">Archive</option><option value="remux">Remux</option></select>
  <select id="sel-variant" class="hidden" value={recipe.variant}><option value="balanced">Balanced</option><option value="best">Best</option></select>
  <select id="sel-codec" class="hidden" value={recipe.codec}><option value="hevc">HEVC</option><option value="av1">AV1</option></select>
  <select id="sel-container" class="hidden" value={recipe.container}><option value="mkv">MKV</option><option value="mp4">MP4</option></select>
{/if}

{#snippet modalQuestion(key: string, section: string, label: string)}
  <button type="button" class="help-q-btn rc-modal-question" data-help-toggle={id(section)}
    aria-controls={id(section)} aria-expanded={Boolean(help[key])}
    aria-label={label} title={label} class:active={help[key]}
    onclick={(event) => toggleModalHelp(key, event)}>?</button>
{/snippet}

{#if layout === 'settings-cards'}
  <div class="rc-cards-stack" bind:this={modalCards}>
    {#if onChoosePreset || onSavePreset}
      {@const collapsed = isSectionCollapsed('presets')}
      <section id={id('sec-presets')} class="rc-card">
        <button type="button" class="rc-card-head" aria-expanded={!collapsed} onclick={() => toggleSection('presets')}>
          <span class="rc-card-head-left">
            <svg class="rc-chevron" class:collapsed width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>
            <span class="rc-card-title">Saved Presets</span>
          </span>
          <span class="rc-card-summary" class:is-ok={Boolean(matchedPreset)}>{presetsSummary}</span>
        </button>
        {#if !collapsed}
          <div class="rc-card-body">
            <div class="rc-setting-row">
              <div class="rc-row-main">
                <div class="rc-row-info">
                  <div class="rc-row-title">Apply Preset</div>
                  <div class="rc-row-desc">
                    {#if matchedPreset}
                      <span style="color:var(--ok);">✓ Matches saved preset <strong>{matchedPreset.name}</strong></span>
                    {:else if recipe.preset_name}
                      Based on preset <strong>{recipe.preset_name}</strong> (modified)
                    {:else}
                      Load a saved encoding preset to fill all recipe fields
                    {/if}
                  </div>
                </div>
                <div class="rc-row-ctrl rc-ctrl-wide">
                  <div class="inline-row">
                    <select
                      id={id('sel-named-preset')}
                      class="full-input"
                      aria-label="Saved preset"
                      value={selectedNamedPreset}
                      onchange={(event) => {
                        const chosenId = event.currentTarget.value;
                        if (chosenId && onChoosePreset) onChoosePreset(chosenId);
                      }}
                    >
                      <option value="">Load saved preset…</option>
                      {#each presets as preset (preset.id)}
                        <option value={preset.id}>{preset.name}</option>
                      {/each}
                    </select>
                    {#if onSavePreset}
                      <button id={id('btn-save-named-preset')} onclick={onSavePreset} class="btn btn-ghost btn-sm" type="button">Save…</button>
                    {/if}
                    {#if onDeletePreset}
                      <button id={id('btn-delete-named-preset')} class="btn btn-ghost btn-sm" class:hidden={!selectedNamedPreset} onclick={() => onDeletePreset(selectedNamedPreset)} type="button" title="Delete saved preset" aria-label="Delete saved preset">×</button>
                    {/if}
                  </div>
                </div>
              </div>
            </div>
          </div>
        {/if}
      </section>
    {/if}

    <!-- Format & Quality -->
    {#if true}
      {@const collapsed = isSectionCollapsed('format')}
      <section id={id('sec-format')} class="rc-card">
        <button type="button" class="rc-card-head" aria-expanded={!collapsed} onclick={() => toggleSection('format')}>
          <span class="rc-card-head-left">
            <svg class="rc-chevron" class:collapsed width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>
            <span class="rc-card-title">Format &amp; Quality</span>
          </span>
          <span class="rc-card-summary">{formatSummary}</span>
        </button>
        {#if !collapsed}
          <div class="rc-card-body">
            <div class="rc-setting-row">
              <div class="rc-row-main">
                <div class="rc-row-info">
                  <div class="rc-row-title">Mode</div>
                  <div class="rc-row-desc">Re-encode for smaller archive size or stream-copy into a new container</div>
                </div>
                <div class="rc-row-ctrl rc-ctrl-sm">
                  <SegmentedControl
                    variant="grid"
                    columns={2}
                    dataSeg={includeHiddenSelects ? 'family' : undefined}
                    ariaLabel="Encoding Mode"
                    options={[
                      { value: 'archive', label: 'Archive' },
                      { value: 'remux', label: 'Remux' },
                    ]}
                    value={recipe.family}
                    onchange={(v) => setRecipe('family', v as EncodeRecipe['family'])}
                  />
                </div>
              </div>
            </div>

            {#if recipe.family !== 'remux'}
              <div class="rc-setting-row">
                <div class="rc-row-main">
                  <div class="rc-row-info">
                    <div class="rc-row-title">Codec</div>
                    <div class="rc-row-desc">HEVC for broad hardware playback; AV1 for highest compression</div>
                  </div>
                  <div class="rc-row-ctrl rc-ctrl-sm">
                    <SegmentedControl
                      variant="grid"
                      columns={2}
                      dataSeg={includeHiddenSelects ? 'codec' : undefined}
                      ariaLabel="Video Codec"
                      options={[
                        { value: 'hevc', label: 'HEVC' },
                        { value: 'av1', label: 'AV1' },
                      ]}
                      value={recipe.codec}
                      onchange={(v) => setRecipe('codec', v as EncodeRecipe['codec'])}
                    />
                  </div>
                </div>
              </div>
            {/if}

            <div class="rc-setting-row">
              <div class="rc-row-main">
                <div class="rc-row-info">
                  <div class="rc-row-title">Container</div>
                  <div class="rc-row-desc">MKV preserves all tracks &amp; subtitles; MP4 maximizes player compatibility</div>
                </div>
                <div class="rc-row-ctrl rc-ctrl-sm">
                  <SegmentedControl
                    variant="grid"
                    columns={2}
                    dataSeg={includeHiddenSelects ? 'container' : undefined}
                    ariaLabel="Container Format"
                    options={[
                      { value: 'mkv', label: 'MKV' },
                      { value: 'mp4', label: 'MP4' },
                    ]}
                    value={recipe.container}
                    onchange={(v) => setRecipe('container', v as EncodeRecipe['container'])}
                  />
                </div>
              </div>
            </div>

            {#if recipe.family !== 'remux'}
              <div class="rc-setting-row">
                <div class="rc-row-main">
                  <div class="rc-row-info">
                    <div class="rc-row-title">Preset Tier</div>
                    <div class="rc-row-desc">Quick default pair for CRF and encoding effort</div>
                  </div>
                  <div class="rc-row-ctrl rc-ctrl-sm">
                    <SegmentedControl
                      variant="grid"
                      columns={2}
                      dataSeg={includeHiddenSelects ? 'variant' : undefined}
                      ariaLabel="Preset Tier"
                      options={[
                        { value: 'balanced', label: 'Balanced' },
                        { value: 'best', label: 'Best' },
                      ]}
                      value={recipe.variant}
                      onchange={(v) => setRecipe('variant', v as EncodeRecipe['variant'])}
                    />
                  </div>
                </div>
              </div>

              <div class="rc-setting-row">
                <div class="rc-row-main rc-row-align-top">
                  <div class="rc-row-info">
                    <div class="rc-row-title">
                      <label for={id('inp-crf')} style="cursor: default;">Constant Quality (CRF <span id={id('lbl-crf-range')}>0–{crfMax}</span>)</label>
                      {@render modalQuestion('crf', 'help-crf-box', 'Which CRF number should I choose?')}
                    </div>
                    <div class="rc-row-desc">Lower = higher quality &amp; larger file · Start at {av1 ? '27' : '20'}</div>
                  </div>
                  <div class="rc-row-ctrl rc-ctrl-wide rc-ctrl-stack">
                    <div class="rc-slider-line">
                      <input id={id('rng-crf')} type="range" aria-label="Constant Quality CRF slider" min="0" max={crfMax} step="1" bind:value={crfDraft} onpointerdown={() => { crfEditing = true; }} onpointerup={() => { crfEditing = false; }} onpointercancel={() => { crfEditing = false; }} onblur={() => { crfEditing = false; }} onchange={(event) => commitCrf(event.currentTarget.value)} class="crf-range-full" style={`--range-pct:${Math.round(((crfDraft ?? 20) / crfMax) * 100)}%`} />
                      <div class="crf-stepper">
                        <button id={id('btn-crf-dec')} type="button" class="crf-step-btn" disabled={(crfDraft ?? 20) <= 0} onclick={() => commitCrf(String((crfDraft ?? 20) - 1))} aria-label="Decrease CRF (higher quality)" title="Decrease CRF (higher quality)">−</button>
                        <input id={id('inp-crf')} class="crf-num-pill" type="number" min="0" max={crfMax} step="1" bind:value={crfDraft} onfocus={() => { crfEditing = true; }} onblur={() => { crfEditing = false; }} onchange={(event) => commitCrf(event.currentTarget.value)} />
                        <button id={id('btn-crf-inc')} type="button" class="crf-step-btn" disabled={(crfDraft ?? 20) >= crfMax} onclick={() => commitCrf(String((crfDraft ?? 20) + 1))} aria-label="Increase CRF (smaller file)" title="Increase CRF (smaller file)">+</button>
                      </div>
                    </div>
                    <SegmentedControl
                      variant="grid"
                      columns={5}
                      ariaLabel="CRF quick presets"
                      options={av1
                        ? [
                            { value: '20', label: '20', title: 'Archival — near-lossless master quality' },
                            { value: '24', label: '24', title: 'High — crisp archival with good savings' },
                            { value: '27', label: '27', title: 'Balanced (Recommended) — best quality-to-size sweet spot' },
                            { value: '30', label: '30', title: 'Compact — strong space savings' },
                            { value: '34', label: '34', title: 'Small — maximum compression for casual viewing' },
                          ]
                        : [
                            { value: '16', label: '16', title: 'Archival — near-lossless master quality' },
                            { value: '18', label: '18', title: 'High — crisp archival with good savings' },
                            { value: '20', label: '20', title: 'Balanced (Recommended) — best quality-to-size sweet spot' },
                            { value: '22', label: '22', title: 'Compact — strong space savings' },
                            { value: '24', label: '24', title: 'Small — maximum compression for casual viewing' },
                          ]}
                      value={String(crfDraft ?? (av1 ? 27 : 20))}
                      onchange={(v) => commitCrf(v)}
                    />
                  </div>
                </div>
                {@render crfHelpBox()}
              </div>

              <div id={id('adv-encode-fields')} class="rc-setting-row">
                <div class="rc-row-main">
                  <div class="rc-row-info">
                    <div class="rc-row-title">
                      <span>Encoding Effort</span>
                      {@render modalQuestion('effort', 'help-effort-box', 'What does Encoding Effort change?')}
                    </div>
                    <div class="rc-row-desc">Higher effort spends more CPU time for smaller files</div>
                  </div>
                  <div class="rc-row-ctrl rc-ctrl-wide">
                    <SegmentedControl
                      id={id('effort-pills')}
                      variant="grid"
                      columns={4}
                      ariaLabel="Encoding Effort"
                      options={efforts.map((effort) => ({ value: effort.key, label: effort.label, title: effort.title }))}
                      value={recipe.effort}
                      onchange={(v) => setRecipe('effort', v)}
                    />
                    {#if includeHiddenSelects}
                      <select id="sel-effort" class="hidden" value={recipe.effort}>
                        {#each efforts as effort (effort.key)}<option value={effort.key}>{effort.key}</option>{/each}
                      </select>
                    {/if}
                  </div>
                </div>
                {@render effortHelpBox()}
              </div>
            {/if}
          </div>
        {/if}
      </section>
    {/if}

    <!-- Video Processing (Encode only) -->
    {#if recipe.family !== 'remux'}
      {@const collapsed = isSectionCollapsed('processing')}
      <section id={id('sec-processing')} class="rc-card">
        <button type="button" class="rc-card-head" aria-expanded={!collapsed} onclick={() => toggleSection('processing')}>
          <span class="rc-card-head-left">
            <svg class="rc-chevron" class:collapsed width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>
            <span class="rc-card-title">Video Processing</span>
          </span>
          <span class="rc-card-summary">{processingSummary}</span>
        </button>
        {#if !collapsed}
          <div class="rc-card-body">
            <div class="rc-setting-row">
              <div class="rc-row-main">
                <div class="rc-row-info">
                  <div class="rc-row-title">
                    <span>Max Resolution</span>
                    {@render modalQuestion('maxres', 'help-max-res-box', 'How does Max Resolution downsampling work?')}
                  </div>
                  <div class="rc-row-desc">Downsamples short edge via Lanczos; never upscales</div>
                </div>
                <div class="rc-row-ctrl rc-ctrl-wide">
                  <SegmentedControl
                    variant="grid"
                    columns={3}
                    ariaLabel="Max Resolution"
                    options={[
                      { value: 'original', label: 'Original' },
                      { value: '2160', label: '2160p' },
                      { value: '1440', label: '1440p' },
                      { value: '1080', label: '1080p' },
                      { value: '720', label: '720p' },
                      { value: '480', label: '480p' },
                    ]}
                    value={(recipe.max_height ?? 0) > 0 ? String(recipe.max_height) : 'original'}
                    onchange={(v) => setRecipe('max_height', v === 'original' ? null : Number(v))}
                  />
                </div>
              </div>
              {@render maxResHelpBox()}
            </div>

            <div class="rc-setting-row">
              <div class="rc-row-main">
                <div class="rc-row-info">
                  <div class="rc-row-title">
                    <span>Rotate / Flip</span>
                    {@render modalQuestion('transform', 'help-transform-box', 'How video rotation and flipping work')}
                  </div>
                  <div class="rc-row-desc">Bakes orientation into pixels and clears rotation tags</div>
                </div>
                <div class="rc-row-ctrl rc-ctrl-wide">
                  <SegmentedControl
                    variant="grid"
                    columns={3}
                    ariaLabel="Rotate or Flip Video"
                    options={[
                      { value: 'none', label: 'Off', title: 'Keep original orientation' },
                      { value: 'rotate_90_cw', label: '90° CW', title: 'Rotate 90° clockwise (transpose=1)' },
                      { value: 'rotate_180', label: '180°', title: 'Rotate 180° upside-down (hflip,vflip)' },
                      { value: 'rotate_90_ccw', label: '90° CCW', title: 'Rotate 90° counter-clockwise (transpose=2)' },
                      { value: 'flip_horizontal', label: 'Flip H', title: 'Mirror horizontally left-to-right (hflip)' },
                      { value: 'flip_vertical', label: 'Flip V', title: 'Flip vertically top-to-bottom (vflip)' },
                    ]}
                    value={recipe.video_transform ?? 'none'}
                    onchange={(v) => setRecipe('video_transform', v as EncodeRecipe['video_transform'])}
                  />
                </div>
              </div>
              {@render transformHelpBox()}
            </div>

            {#if !av1}
              <div class="rc-setting-row">
                <div class="rc-row-main">
                  <div class="rc-row-info">
                    <div class="rc-row-title">
                      <span>Fine-Tuning</span>
                      {@render modalQuestion('tune', 'help-tune-box', 'What do Content Tune and AQ control?')}
                      <button type="button" id={id('btn-anime-preset-quick')} onclick={handleAnimePreset} class="accent-pill-btn" style="padding:1px 7px;font-size:10.5px;margin-left:4px;white-space:nowrap;" title="Sets Tune: Animation + 10-bit + AQ Mode 3">Anime Preset</button>
                    </div>
                    <div class="rc-row-desc">Content tune and adaptive quantization for libx265</div>
                  </div>
                  <div class="rc-row-ctrl rc-ctrl-wide">
                    <div class="seg-pair-grid">
                      <select id={id('sel-tune')} aria-label="Content Tune" onchange={(event) => setRecipe('tune', event.currentTarget.value || null)} class="full-input" value={recipe.tune ?? ''}>
                        <option value="">Tune: Default</option>
                        <option value="animation">Tune: Anime</option>
                        <option value="grain">Tune: Film / Grain</option>
                        <option value="fastdecode">Tune: Fast Decode</option>
                      </select>
                      <select id={id('sel-aq-mode')} aria-label="Adaptive Quantization Mode" onchange={(event) => setRecipe('aq_mode', Number(event.currentTarget.value) || null)} class="full-input" value={!recipe.aq_mode ? '' : String(recipe.aq_mode)} title="Adaptive Quantization bit allocation">
                        <option value="">AQ: Default</option>
                        <option value="3">AQ 3: Dark/Flat</option>
                        <option value="1">AQ 1: Uniform</option>
                      </select>
                    </div>
                  </div>
                </div>
                {@render tuneHelpBox()}
              </div>

              <div class="rc-setting-row">
                <div class="rc-row-main">
                  <div class="rc-row-info">
                    <div class="rc-row-title">
                      <label for={id('inp-hevc-denoise')} style="cursor: default;">Noise Reduction (Denoise)</label>
                      {@render modalQuestion('hevc_nr', 'help-hevc-nr-box', 'What does H.265 Noise Reduction do?')}
                    </div>
                    <div class="rc-row-desc">Fast built-in libx265 DCT denoiser (0–2000)</div>
                  </div>
                  <div class="rc-row-ctrl rc-ctrl-wide rc-ctrl-inline">
                    <div style="flex:1;min-width:0;">
                      <SegmentedControl
                        variant="grid"
                        columns={4}
                        ariaLabel="H.265 Noise Reduction presets"
                        options={[
                          { value: '0', label: 'Off' },
                          { value: '150', label: 'Light' },
                          { value: '300', label: 'Medium' },
                          { value: '600', label: 'Strong' },
                        ]}
                        value={String(recipe.hevc_denoise ?? 0)}
                        onchange={(v) => setHevcDenoise(Number(v))}
                      />
                    </div>
                    <input id={id('inp-hevc-denoise')} class="crf-num-pill" style="width:54px;flex-shrink:0;" type="number" min="0" max="2000" step="50" value={recipe.hevc_denoise ?? 0} onchange={(event) => setHevcDenoise(Number(event.currentTarget.value))} aria-label="HEVC Noise Reduction strength (0 to 2000)" />
                  </div>
                </div>
                {@render hevcNrHelpBox()}
              </div>
            {:else}
              <div class="rc-setting-row">
                <div class="rc-row-main rc-row-align-top">
                  <div class="rc-row-info">
                    <div class="rc-row-title">
                      <label for={id('inp-film-grain')} style="cursor: default;">Film Grain Synthesis (FGS)</label>
                      {@render modalQuestion('fgs', 'help-fgs-box', 'What does AV1 Film Grain Synthesis do?')}
                    </div>
                    <div class="rc-row-desc">Models film grain separately to save bitrate on grainy footage</div>
                  </div>
                  <div class="rc-row-ctrl rc-ctrl-wide rc-ctrl-stack">
                    <div class="rc-slider-line">
                      <input id={id('rng-film-grain')} class="full-range" type="range" min="0" max="50" step="1" bind:value={filmGrainDraft} onpointerdown={() => { filmGrainEditing = true; }} onpointerup={() => { filmGrainEditing = false; }} onpointercancel={() => { filmGrainEditing = false; }} onblur={() => { filmGrainEditing = false; }} onchange={(event) => setFilmGrain(Number(event.currentTarget.value))} aria-label="AV1 Film Grain level slider (0 to 50)" />
                      <input id={id('inp-film-grain')} class="crf-num-pill" type="number" min="0" max="50" step="1" bind:value={filmGrainDraft} onfocus={() => { filmGrainEditing = true; }} onblur={() => { filmGrainEditing = false; }} onchange={(event) => setFilmGrain(Number(event.currentTarget.value))} aria-label="AV1 Film Grain level (0 to 50)" />
                    </div>
                    <SegmentedControl
                      variant="grid"
                      columns={6}
                      ariaLabel="AV1 Film Grain Synthesis presets"
                      options={[
                        { value: '0', label: 'Off', title: 'Disable Film Grain Synthesis' },
                        { value: '4', label: '4', title: 'Set Film Grain Synthesis level to 4' },
                        { value: '8', label: '8', title: 'Set Film Grain Synthesis level to 8' },
                        { value: '15', label: '15', title: 'Set Film Grain Synthesis level to 15' },
                        { value: '25', label: '25', title: 'Set Film Grain Synthesis level to 25' },
                        { value: '40', label: '40', title: 'Set Film Grain Synthesis level to 40' },
                      ]}
                      value={String(recipe.film_grain ?? 0)}
                      onchange={(v) => setFilmGrain(Number(v))}
                    />
                  </div>
                </div>
                {#if (recipe.film_grain ?? 0) > 0}
                  {@const preDenoiseActive = (recipe.denoise_filter ?? 'off') !== 'off'}
                  <div class="rc-sub-switch">
                    <SwitchRow
                      variant="row"
                      id={id('chk-fgs-denoise')}
                      title="Denoise before encoding"
                      subtitle={preDenoiseActive ? 'Auto-off (film-grain-denoise=0) while Pre-Encode Denoise is active' : 'SVT-AV1 MCTF denoise + re-synthesize grain on decode'}
                      style={preDenoiseActive ? 'opacity:0.65;cursor:not-allowed;' : 'cursor: default;'}
                      disabled={preDenoiseActive}
                      checked={!preDenoiseActive && (recipe.film_grain_denoise ?? true)}
                      onchange={(checked) => setRecipe('film_grain_denoise', checked)}
                    />
                  </div>
                {/if}
                {@render fgsHelpBox()}
              </div>
            {/if}

            <div class="rc-setting-row">
              <div class="rc-row-main">
                <div class="rc-row-info">
                  <div class="rc-row-title">
                    <span>Pre-Encode Video Denoise</span>
                    {@render modalQuestion('vf_denoise', 'help-vf-denoise-box', 'What does Pre-Encode Video Denoise do?')}
                  </div>
                  <div class="rc-row-desc">Cleans shimmer, chroma speckles, or snow before encoding</div>
                </div>
                <div class="rc-row-ctrl rc-ctrl-wide">
                  <SegmentedControl
                    variant="grid"
                    columns={2}
                    ariaLabel="Pre-Encode Video Denoise presets"
                    options={[
                      { value: 'off', label: 'Off', title: 'No pre-encode video denoise filter' },
                      { value: 'temporal', label: 'Temporal', title: 'Adaptive temporal shimmer/crawl cleanup without softening edges (atadenoise)' },
                      { value: 'chroma_speckles', label: 'Chroma Speckles', title: 'High-ISO / old-sensor random RGB speckles (hqdn3d=1.5:6:3:8)' },
                      { value: 'general', label: 'General', title: 'Gentle spatial + temporal denoise that preserves skin/fabric detail (hqdn3d=1.5:2:4:5)' },
                    ]}
                    value={recipe.denoise_filter ?? 'off'}
                    onchange={(v) => setRecipe('denoise_filter', v as EncodeRecipe['denoise_filter'])}
                  />
                </div>
              </div>
              {@render vfDenoiseHelpBox()}
            </div>
          </div>
        {/if}
      </section>
    {/if}

    <!-- Advanced & Compatibility -->
    {#if true}
      {@const collapsed = isSectionCollapsed('advanced')}
      <section id={id('sec-advanced')} class="rc-card">
        <button type="button" class="rc-card-head" aria-expanded={!collapsed} onclick={() => toggleSection('advanced')}>
          <span class="rc-card-head-left">
            <svg class="rc-chevron" class:collapsed width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>
            <span class="rc-card-title">Advanced &amp; Compatibility</span>
          </span>
          <span class="rc-card-summary">{advancedSummary}</span>
        </button>
        {#if !collapsed}
          <div class="rc-card-body">
            {#if recipe.family !== 'remux'}
              <div class="rc-setting-row">
                <SwitchRow
                  variant="row"
                  id={id('chk-ten-bit')}
                  subtitle="On by default (HEVC Main 10 & AV1) — smoother gradients with less banding"
                  checked={recipe.ten_bit ?? true}
                  onchange={(checked) => setRecipe('ten_bit', checked)}
                >
                  {#snippet titleContent()}
                    <span style="display:inline-flex;align-items:center;">
                      <label for={id('chk-ten-bit')} style="cursor: default;">10-bit Color Depth</label>
                      {@render modalQuestion('tenbit', 'help-tenbit-box', 'What does 10-bit Color Depth ON vs OFF do?')}
                    </span>
                  {/snippet}
                </SwitchRow>
                {@render tenBitHelpBox()}
              </div>

              <div class="rc-setting-row">
                <SwitchRow
                  variant="row"
                  id={id('chk-tolerant-decode')}
                  subtitle="Skip corrupt input frames instead of aborting on damaged files"
                  checked={Boolean(recipe.tolerant_decode)}
                  onchange={(checked) => setRecipe('tolerant_decode', checked)}
                >
                  {#snippet titleContent()}
                    <span style="display:inline-flex;align-items:center;">
                      <label for={id('chk-tolerant-decode')} style="cursor: default;">Tolerant Decode</label>
                      {@render modalQuestion('tolerant', 'help-tolerant-box', 'What does Tolerant Decode do?')}
                    </span>
                  {/snippet}
                </SwitchRow>
                {@render tolerantHelpBox()}
              </div>

            {/if}

            <div class="rc-setting-row">
              <SwitchRow
                variant="row"
                id={id('chk-compat-force-override')}
                subtitle="May use the first video angle, convert or omit incompatible tracks. Safety checks still apply."
                checked={Boolean(compat.force_override_gates)}
                onchange={(checked) => setCompat((ov) => { ov.force_override_gates = checked; })}
              >
                {#snippet titleContent()}
                  <span style="display:inline-flex;align-items:center;">
                    <label for={id('chk-compat-force-override')} style="cursor: default;">Allow compatibility fallbacks</label>
                    {@render modalQuestion('compat', 'help-compat-box', 'How gated video compatibility settings work')}
                  </span>
                {/snippet}
              </SwitchRow>
              {@render compatHelpBox()}
            </div>

            {#if recipe.family !== 'remux'}
              <div class="rc-setting-row">
                <SwitchRow
                  variant="row"
                  id={id('chk-compat-deinterlace')}
                  title="Allow Deinterlace (bwdif)"
                  subtitle="Deinterlace interlaced sources first (before scale & denoise)"
                  checked={Boolean(compat.allow_deinterlace)}
                  onchange={(checked) => setCompat((ov) => { ov.allow_deinterlace = checked; })}
                />
              </div>

              <div class="rc-setting-row">
                <SwitchRow
                  variant="row"
                  id={id('chk-compat-pixfmt')}
                  title="Convert Pixel Format → 4:2:0"
                  subtitle="Allow 4:2:2 / 4:4:4 / legacy pixel formats"
                  checked={Boolean(compat.allow_pix_fmt_convert)}
                  onchange={(checked) => setCompat((ov) => { ov.allow_pix_fmt_convert = checked; })}
                />
              </div>

              <div class="rc-setting-row">
                <div class="rc-row-main">
                  <div class="rc-row-info">
                    <div class="rc-row-title">HDR Handling</div>
                    <div class="rc-row-desc">Pause for review, tonemap to Rec.709 SDR, or encode 10-bit HDR</div>
                  </div>
                  <div class="rc-row-ctrl rc-ctrl-wide">
                    <SegmentedControl
                      variant="grid"
                      columns={3}
                      ariaLabel="HDR Handling"
                      options={[
                        { value: 'gate', label: 'Gate (Ask)', title: 'Pause HDR videos for per-file decision' },
                        { value: 'sdr', label: 'HDR → SDR', title: 'Tonemap HDR to Rec.709 SDR automatically' },
                        { value: 'hdr', label: 'Allow HDR', title: 'Encode 10-bit HDR / wide-gamut directly' },
                      ]}
                      value={hdrMode}
                      onchange={(v) => setCompat((ov) => {
                        ov.tonemap_hdr_to_sdr = v === 'sdr';
                        ov.allow_hdr_encode = v === 'hdr';
                      })}
                    />
                  </div>
                </div>
              </div>
            {/if}

            {#if recipe.container === 'mp4'}
              <div class="rc-setting-row">
                <SwitchRow
                  variant="row"
                  id={id('chk-compat-mp4-aac')}
                  title="MP4 Audio → AAC"
                  subtitle="Transcode MP4-incompatible audio tracks to AAC"
                  checked={compat.allow_mp4_audio_aac_fallback}
                  onchange={(checked) => setCompat((ov) => { ov.allow_mp4_audio_aac_fallback = checked; })}
                />
              </div>
              <div class="rc-setting-row">
                <SwitchRow
                  variant="row"
                  id={id('chk-compat-mp4-sub')}
                  title="MP4 Subs → mov_text"
                  subtitle="Convert text subtitles to MP4 mov_text"
                  checked={compat.allow_mp4_sub_mov_text_fallback}
                  onchange={(checked) => setCompat((ov) => { ov.allow_mp4_sub_mov_text_fallback = checked; })}
                />
              </div>
              <div class="rc-setting-row">
                <SwitchRow
                  variant="row"
                  id={id('chk-compat-mp4-omit')}
                  title="Omit Incompatible MP4 Tracks"
                  subtitle="Drop tracks that cannot be muxed into MP4"
                  checked={compat.omit_incompatible_tracks}
                  onchange={(checked) => setCompat((ov) => { ov.omit_incompatible_tracks = checked; })}
                />
              </div>
            {/if}

            {#if recipe.family !== 'remux'}
              <div class="rc-setting-row">
                <div class="rc-row-main rc-row-align-top">
                  <div class="rc-row-info">
                    <div class="rc-row-title">
                      <label for={id('inp-custom-flags')}>Custom FFmpeg Flags</label>
                      {@render modalQuestion('custom_flags', 'help-custom-flags-box', 'How custom FFmpeg output flags work')}
                      {#if recipe.custom_flags?.trim()}
                        <button type="button" class="btn-link" style="font-size:10.5px;margin-left:4px;" onclick={() => setRecipe('custom_flags', null)}>Clear</button>
                      {/if}
                    </div>
                    <div class="rc-row-desc">Extra output arguments appended to FFmpeg</div>
                  </div>
                  <div class="rc-row-ctrl rc-ctrl-wide rc-ctrl-stack">
                    <input
                      id={id('inp-custom-flags')}
                      type="text"
                      class="full-input mono"
                      style="font-size:11px;"
                      placeholder='e.g. -vf "scale=-2:1080" -c:a aac -b:a 128k'
                      value={recipe.custom_flags ?? ''}
                      onchange={(event) => {
                        const cleaned = event.currentTarget.value.trim();
                        setRecipe('custom_flags', cleaned ? cleaned : null);
                      }}
                    />
                    <div class="rc-flags-tools">
                      <div class="flag-chip-row" style="margin:0;">
                        {#each QUICK_CUSTOM_FLAGS as item (item.flag)}
                          {@const active = hasCustomFlag(item.flag)}
                          <button
                            type="button"
                            class="flag-chip"
                            class:active={active}
                            onclick={() => toggleCustomFlag(item.flag)}
                            title={item.flag}
                          >
                            {active ? '✓' : '+'} {item.label}
                          </button>
                        {/each}
                      </div>
                      <select
                        id={id('sel-common-flags')}
                        class="full-input"
                        style="width:auto;min-width:140px;flex:1;"
                        aria-label="Add common FFmpeg flag"
                        value=""
                        onchange={(event) => {
                          const val = event.currentTarget.value;
                          event.currentTarget.value = '';
                          if (val) toggleCustomFlag(val);
                        }}
                      >
                        <option value="">Add common flag…</option>
                        {#each COMMON_CUSTOM_FLAGS as item (item.flag)}
                          <option value={item.flag}>
                            {hasCustomFlag(item.flag) ? '✓ ' : '+ '}{item.label} ({item.flag})
                          </option>
                        {/each}
                      </select>
                    </div>
                  </div>
                </div>
                {@render customFlagsHelpBox()}
              </div>
            {/if}
          </div>
        {/if}
      </section>
    {/if}
  </div>
{:else}
  {#if onChoosePreset}
    <div class="field-block">
      <span class="field-label">Saved Presets</span>
      <div class="preset-actions">
        <select
          id={id('sel-named-preset')}
          class="full-input"
          aria-label="Saved preset"
          value={selectedNamedPreset}
          onchange={(event) => {
            const chosenId = event.currentTarget.value;
            if (chosenId) onChoosePreset(chosenId);
          }}
        >
          <option value="" disabled>{recipe.preset_name ? presetsSummary : 'Load saved preset…'}</option>
          {#each presets as preset (preset.id)}
            <option value={preset.id}>{preset.name}</option>
          {/each}
        </select>
        {#if onSavePreset}
          <button id={id('btn-save-named-preset')} onclick={onSavePreset} class="btn btn-ghost btn-sm" type="button">Save…</button>
        {/if}
        {#if onDeletePreset}
          <button id={id('btn-delete-named-preset')} class="btn btn-ghost btn-sm" style:visibility={selectedNamedPreset ? "visible" : "hidden"} disabled={!selectedNamedPreset} onclick={() => onDeletePreset(selectedNamedPreset)} type="button" title="Delete saved preset" aria-label="Delete saved preset">×</button>
        {/if}
      </div>
    </div>
  {/if}

  <!-- Default stacked narrow sidebar layout (unchanged) -->
  <div class="field-block">
    <span class="field-label">Mode</span>
    <SegmentedControl
      variant="grid"
      columns={2}
      dataSeg={includeHiddenSelects ? 'family' : undefined}
      ariaLabel="Encoding Mode"
      options={[
        { value: 'archive', label: 'Archive' },
        { value: 'remux', label: 'Remux' },
      ]}
      value={recipe.family}
      onchange={(v) => setRecipe('family', v as EncodeRecipe['family'])}
    />
  </div>

  <div id={id('wrap-encode-controls')} class="sidebar-panel-stack" class:hidden={recipe.family === 'remux'}>
    <div class="seg-pair-grid">
      <div class="field-block">
        <span class="field-label">Codec</span>
        <SegmentedControl
          variant="grid"
          columns={2}
          dataSeg={includeHiddenSelects ? 'codec' : undefined}
          ariaLabel="Video Codec"
          options={[
            { value: 'hevc', label: 'HEVC' },
            { value: 'av1', label: 'AV1' },
          ]}
          value={recipe.codec}
          onchange={(v) => setRecipe('codec', v as EncodeRecipe['codec'])}
        />
      </div>
      <div class="field-block">
        <span class="field-label">Container</span>
        <SegmentedControl
          variant="grid"
          columns={2}
          dataSeg={includeHiddenSelects ? 'container' : undefined}
          ariaLabel="Container Format"
          options={[
            { value: 'mkv', label: 'MKV' },
            { value: 'mp4', label: 'MP4' },
          ]}
          value={recipe.container}
          onchange={(v) => setRecipe('container', v as EncodeRecipe['container'])}
        />
      </div>
    </div>

    <div class="field-block">
      <span class="field-label">Preset Tier</span>
      <SegmentedControl
        variant="grid"
        columns={2}
        dataSeg={includeHiddenSelects ? 'variant' : undefined}
        ariaLabel="Preset Tier"
        options={[
          { value: 'balanced', label: 'Balanced' },
          { value: 'best', label: 'Best' },
        ]}
        value={recipe.variant}
        onchange={(v) => setRecipe('variant', v as EncodeRecipe['variant'])}
      />
    </div>

    <div class="field-block">
      <div class="setup-row-between">
        <span class="field-label" style="display:inline-flex;align-items:center;">
          <label for={id('inp-crf')} style="cursor: default;">Constant Quality (CRF <span id={id('lbl-crf-range')}>0–{crfMax}</span>)</label>
          <button type="button" class="help-q-btn" data-help-toggle={id('help-crf-box')} aria-expanded={Boolean(help['crf'])} class:active={help['crf']} onclick={() => help['crf'] = !help['crf']} title="Which CRF number should I choose?">?</button>
        </span>
        <div class="crf-stepper">
          <button id={id('btn-crf-dec')} type="button" class="crf-step-btn" disabled={(crfDraft ?? 20) <= 0} onclick={() => commitCrf(String((crfDraft ?? 20) - 1))} aria-label="Decrease CRF (higher quality)" title="Decrease CRF (higher quality)">−</button>
          <input id={id('inp-crf')} class="crf-num-pill" type="number" min="0" max={crfMax} step="1" bind:value={crfDraft} onfocus={() => { crfEditing = true; }} onblur={() => { crfEditing = false; }} onchange={(event) => commitCrf(event.currentTarget.value)} />
          <button id={id('btn-crf-inc')} type="button" class="crf-step-btn" disabled={(crfDraft ?? 20) >= crfMax} onclick={() => commitCrf(String((crfDraft ?? 20) + 1))} aria-label="Increase CRF (smaller file)" title="Increase CRF (smaller file)">+</button>
        </div>
      </div>
      <input id={id('rng-crf')} type="range" aria-label="Constant Quality CRF slider" min="0" max={crfMax} step="1" bind:value={crfDraft} onpointerdown={() => { crfEditing = true; }} onpointerup={() => { crfEditing = false; }} onpointercancel={() => { crfEditing = false; }} onblur={() => { crfEditing = false; }} onchange={(event) => commitCrf(event.currentTarget.value)} class="crf-range-full" style={`--range-pct:${Math.round(((crfDraft ?? 20) / crfMax) * 100)}%`} />
      <div class="crf-hints"><span>Higher quality</span><span>Smaller file</span></div>
      <SegmentedControl
        variant="grid"
        columns={5}
        ariaLabel="CRF quick presets"
        options={av1
          ? [
              { value: '20', label: '20', title: 'Archival — near-lossless master quality' },
              { value: '24', label: '24', title: 'High — crisp archival with good savings' },
              { value: '27', label: '27', title: 'Balanced (Recommended) — best quality-to-size sweet spot' },
              { value: '30', label: '30', title: 'Compact — strong space savings' },
              { value: '34', label: '34', title: 'Small — maximum compression for casual viewing' },
            ]
          : [
              { value: '16', label: '16', title: 'Archival — near-lossless master quality' },
              { value: '18', label: '18', title: 'High — crisp archival with good savings' },
              { value: '20', label: '20', title: 'Balanced (Recommended) — best quality-to-size sweet spot' },
              { value: '22', label: '22', title: 'Compact — strong space savings' },
              { value: '24', label: '24', title: 'Small — maximum compression for casual viewing' },
            ]}
        value={String(crfDraft ?? (av1 ? 27 : 20))}
        onchange={(v) => commitCrf(v)}
      />
      {@render crfHelpBox()}
    </div>

    <div id={id('adv-encode-fields')} class="field-block">
      <span class="field-label" style="display:inline-flex;align-items:center;">
        <span>Encoding Effort</span>
        <button type="button" class="help-q-btn" data-help-toggle={id('help-effort-box')} aria-expanded={Boolean(help['effort'])} class:active={help['effort']} onclick={() => help['effort'] = !help['effort']} title="What does Encoding Effort change?">?</button>
      </span>
      <SegmentedControl
        id={id('effort-pills')}
        variant="grid"
        columns={4}
        ariaLabel="Encoding Effort"
        options={efforts.map((effort) => ({ value: effort.key, label: effort.label, title: effort.title }))}
        value={recipe.effort}
        onchange={(v) => setRecipe('effort', v)}
      />
      <div class="crf-hints"><span>Faster encode</span><span>Smaller file (more CPU time)</span></div>
      {#if includeHiddenSelects}
        <select id="sel-effort" class="hidden" value={recipe.effort}>
          {#each efforts as effort (effort.key)}<option value={effort.key}>{effort.key}</option>{/each}
        </select>
      {/if}
      {@render effortHelpBox()}
    </div>

    <div class="field-block">
      <span class="field-label" style="display:inline-flex;align-items:center;">
        <span>Max Resolution</span>
        <button type="button" class="help-q-btn" data-help-toggle={id('help-max-res-box')} aria-expanded={Boolean(help['maxres'])} class:active={help['maxres']} onclick={() => help['maxres'] = !help['maxres']} title="How does Max Resolution downsampling work?">?</button>
      </span>
      <SegmentedControl
        variant="grid"
        columns={3}
        ariaLabel="Max Resolution"
        options={[
          { value: 'original', label: 'Original' },
          { value: '2160', label: '2160p' },
          { value: '1440', label: '1440p' },
          { value: '1080', label: '1080p' },
          { value: '720', label: '720p' },
          { value: '480', label: '480p' },
        ]}
        value={(recipe.max_height ?? 0) > 0 ? String(recipe.max_height) : 'original'}
        onchange={(v) => setRecipe('max_height', v === 'original' ? null : Number(v))}
      />
      {@render maxResHelpBox()}
    </div>

    <div class="field-block">
      <span class="field-label" style="display:inline-flex;align-items:center;">
        <span>Rotate / Flip</span>
        <button type="button" class="help-q-btn" data-help-toggle={id('help-transform-box')} aria-expanded={Boolean(help['transform'])} class:active={help['transform']} onclick={() => help['transform'] = !help['transform']} title="How video rotation and flipping work">?</button>
      </span>
      <SegmentedControl
        variant="grid"
        columns={3}
        ariaLabel="Rotate or Flip Video"
        options={[
          { value: 'none', label: 'Off', title: 'Keep original orientation' },
          { value: 'rotate_90_cw', label: '90° CW', title: 'Rotate 90° clockwise (transpose=1)' },
          { value: 'rotate_180', label: '180°', title: 'Rotate 180° upside-down (hflip,vflip)' },
          { value: 'rotate_90_ccw', label: '90° CCW', title: 'Rotate 90° counter-clockwise (transpose=2)' },
          { value: 'flip_horizontal', label: 'Flip H', title: 'Mirror horizontally left-to-right (hflip)' },
          { value: 'flip_vertical', label: 'Flip V', title: 'Flip vertically top-to-bottom (vflip)' },
        ]}
        value={recipe.video_transform ?? 'none'}
        onchange={(v) => setRecipe('video_transform', v as EncodeRecipe['video_transform'])}
      />
      {@render transformHelpBox()}
    </div>

    <div class="field-block" class:hidden={av1}>
      <div class="setup-row-between" style="gap:6px;">
        <span class="field-label" style="display:inline-flex;align-items:center;white-space:nowrap;">
          <span>Fine-Tuning</span>
          <button type="button" class="help-q-btn" data-help-toggle={id('help-tune-box')} aria-expanded={Boolean(help['tune'])} class:active={help['tune']} onclick={() => help['tune'] = !help['tune']} title="What do Content Tune and AQ control?">?</button>
        </span>
        <button type="button" id={id('btn-anime-preset-quick')} onclick={handleAnimePreset} class="accent-pill-btn" class:hidden={av1} style="padding:2px 8px;font-size:10.5px;white-space:nowrap;" title="Sets Tune: Animation + 10-bit + AQ Mode 3">Anime Preset</button>
      </div>
      <div class="seg-pair-grid">
        <select id={id('sel-tune')} aria-label="Content Tune" onchange={(event) => setRecipe('tune', event.currentTarget.value || null)} class="full-input" disabled={av1} value={av1 ? '' : recipe.tune ?? ''}>
          <option value="">Tune: Default</option>
          <option value="animation">Tune: Anime</option>
          <option value="grain">Tune: Film / Grain</option>
          <option value="fastdecode">Tune: Fast Decode</option>
        </select>
        <select id={id('sel-aq-mode')} aria-label="Adaptive Quantization Mode" onchange={(event) => setRecipe('aq_mode', Number(event.currentTarget.value) || null)} class="full-input" disabled={av1} value={av1 || !recipe.aq_mode ? '' : String(recipe.aq_mode)} title="Adaptive Quantization bit allocation">
          <option value="">AQ: Default</option>
          <option value="3">AQ 3: Dark/Flat</option>
          <option value="1">AQ 1: Uniform</option>
        </select>
      </div>
      {@render tuneHelpBox()}
    </div>

    <div class="field-block" class:hidden={!av1}>
      <div class="setup-row-between" style="gap:6px;">
        <span class="field-label" style="display:inline-flex;align-items:center;white-space:nowrap;">
          <label for={id('inp-film-grain')} style="cursor: default;">Film Grain Synthesis (FGS)</label>
          <button type="button" class="help-q-btn" data-help-toggle={id('help-fgs-box')} aria-expanded={Boolean(help['fgs'])} class:active={help['fgs']} onclick={() => help['fgs'] = !help['fgs']} title="What does AV1 Film Grain Synthesis do?">?</button>
        </span>
        <input id={id('inp-film-grain')} class="crf-num-pill" type="number" min="0" max="50" step="1" bind:value={filmGrainDraft} onfocus={() => { filmGrainEditing = true; }} onblur={() => { filmGrainEditing = false; }} onchange={(event) => setFilmGrain(Number(event.currentTarget.value))} aria-label="AV1 Film Grain level (0 to 50)" />
      </div>
      <input id={id('rng-film-grain')} class="full-range" type="range" min="0" max="50" step="1" bind:value={filmGrainDraft} onpointerdown={() => { filmGrainEditing = true; }} onpointerup={() => { filmGrainEditing = false; }} onpointercancel={() => { filmGrainEditing = false; }} onblur={() => { filmGrainEditing = false; }} onchange={(event) => setFilmGrain(Number(event.currentTarget.value))} aria-label="AV1 Film Grain level slider (0 to 50)" />
      <SegmentedControl
        variant="grid"
        columns={6}
        ariaLabel="AV1 Film Grain Synthesis presets"
        options={[
          { value: '0', label: 'Off', title: 'Disable Film Grain Synthesis' },
          { value: '4', label: '4', title: 'Set Film Grain Synthesis level to 4' },
          { value: '8', label: '8', title: 'Set Film Grain Synthesis level to 8' },
          { value: '15', label: '15', title: 'Set Film Grain Synthesis level to 15' },
          { value: '25', label: '25', title: 'Set Film Grain Synthesis level to 25' },
          { value: '40', label: '40', title: 'Set Film Grain Synthesis level to 40' },
        ]}
        value={String(recipe.film_grain ?? 0)}
        onchange={(v) => setFilmGrain(Number(v))}
      />
      {#if (recipe.film_grain ?? 0) > 0}
        {@const preDenoiseActive = (recipe.denoise_filter ?? 'off') !== 'off'}
        <SwitchRow
          variant="card"
          id={id('chk-fgs-denoise')}
          title="Denoise before encoding"
          subtitle={preDenoiseActive ? 'Auto-off (film-grain-denoise=0) while Pre-Encode Denoise is active' : 'SVT-AV1 MCTF denoise + re-synthesize grain on decode'}
          style={preDenoiseActive ? 'padding-top:4px;opacity:0.65;cursor:not-allowed;' : 'padding-top:4px;cursor: default;'}
          disabled={preDenoiseActive}
          checked={!preDenoiseActive && (recipe.film_grain_denoise ?? true)}
          onchange={(checked) => setRecipe('film_grain_denoise', checked)}
        />
      {/if}
      {@render fgsHelpBox()}
    </div>

    <div class="field-block" class:hidden={av1}>
      <div class="setup-row-between" style="gap:6px;">
        <span class="field-label" style="display:inline-flex;align-items:center;white-space:nowrap;">
          <label for={id('inp-hevc-denoise')} style="cursor: default;">Noise Reduction (Denoise)</label>
          <button type="button" class="help-q-btn" data-help-toggle={id('help-hevc-nr-box')} aria-expanded={Boolean(help['hevc_nr'])} class:active={help['hevc_nr']} onclick={() => help['hevc_nr'] = !help['hevc_nr']} title="What does H.265 Noise Reduction do?">?</button>
        </span>
        <input id={id('inp-hevc-denoise')} class="crf-num-pill" style="width:56px;" type="number" min="0" max="2000" step="50" value={recipe.hevc_denoise ?? 0} onchange={(event) => setHevcDenoise(Number(event.currentTarget.value))} aria-label="HEVC Noise Reduction strength (0 to 2000)" />
      </div>
      <SegmentedControl
        variant="grid"
        columns={4}
        ariaLabel="H.265 Noise Reduction presets"
        options={[
          { value: '0', label: 'Off' },
          { value: '150', label: 'Light' },
          { value: '300', label: 'Medium' },
          { value: '600', label: 'Strong' },
        ]}
        value={String(recipe.hevc_denoise ?? 0)}
        onchange={(v) => setHevcDenoise(Number(v))}
      />
      {@render hevcNrHelpBox()}
    </div>

    <div class="field-block">
      <div class="setup-row-between" style="gap:6px;">
        <span class="field-label" style="display:inline-flex;align-items:center;white-space:nowrap;">
          <span>Pre-Encode Video Denoise</span>
          <button type="button" class="help-q-btn" data-help-toggle={id('help-vf-denoise-box')} aria-expanded={Boolean(help['vf_denoise'])} class:active={help['vf_denoise']} onclick={() => help['vf_denoise'] = !help['vf_denoise']} title="What does Pre-Encode Video Denoise do?">?</button>
        </span>
      </div>
      <SegmentedControl
        variant="grid"
        columns={2}
        ariaLabel="Pre-Encode Video Denoise presets"
        options={[
          { value: 'off', label: 'Off', title: 'No pre-encode video denoise filter' },
          { value: 'temporal', label: 'Temporal', title: 'Adaptive temporal shimmer/crawl cleanup without softening edges (atadenoise)' },
          { value: 'chroma_speckles', label: 'Chroma Speckles', title: 'High-ISO / old-sensor random RGB speckles (hqdn3d=1.5:6:3:8)' },
          { value: 'general', label: 'General', title: 'Gentle spatial + temporal denoise that preserves skin/fabric detail (hqdn3d=1.5:2:4:5)' },
        ]}
        value={recipe.denoise_filter ?? 'off'}
        onchange={(v) => setRecipe('denoise_filter', v as EncodeRecipe['denoise_filter'])}
      />
      {@render vfDenoiseHelpBox()}
    </div>

    <div class="field-block">
      <SwitchRow
        variant="card"
        id={id('chk-ten-bit')}
        subtitle="On by default (HEVC Main 10 & AV1)"
        style="padding-top:2px;"
        checked={recipe.ten_bit ?? true}
        onchange={(checked) => setRecipe('ten_bit', checked)}
      >
        {#snippet titleContent()}
          <span style="display:inline-flex;align-items:center;">
            <label for={id('chk-ten-bit')} style="cursor: default;">10-bit Color Depth</label>
            <button type="button" class="help-q-btn" data-help-toggle={id('help-tenbit-box')} aria-expanded={Boolean(help['tenbit'])} class:active={help['tenbit']} onclick={() => help['tenbit'] = !help['tenbit']} title="What does 10-bit Color Depth ON vs OFF do?">?</button>
          </span>
        {/snippet}
      </SwitchRow>
      {@render tenBitHelpBox()}
    </div>

    <div class="field-block">
      <SwitchRow
        variant="card"
        id={id('chk-tolerant-decode')}
        subtitle="Skip corrupt input frames instead of aborting"
        style="padding-top:2px;"
        checked={Boolean(recipe.tolerant_decode)}
        onchange={(checked) => setRecipe('tolerant_decode', checked)}
      >
        {#snippet titleContent()}
          <span style="display:inline-flex;align-items:center;">
            <label for={id('chk-tolerant-decode')} style="cursor: default;">Tolerant Decode</label>
            <button type="button" class="help-q-btn" data-help-toggle={id('help-tolerant-box')} aria-expanded={Boolean(help['tolerant'])} class:active={help['tolerant']} onclick={() => help['tolerant'] = !help['tolerant']} title="What does Tolerant Decode do?">?</button>
          </span>
        {/snippet}
      </SwitchRow>
      {@render tolerantHelpBox()}
    </div>

    <div class="field-block">
      <div class="setup-row-between" style="gap:6px;">
        <span class="field-label" style="display:inline-flex;align-items:center;white-space:nowrap;">
          <label for={id('inp-custom-flags')}>Custom FFmpeg Flags</label>
          <button type="button" class="help-q-btn" data-help-toggle={id('help-custom-flags-box')} aria-expanded={Boolean(help['custom_flags'])} class:active={help['custom_flags']} onclick={() => help['custom_flags'] = !help['custom_flags']} title="How custom FFmpeg output flags work">?</button>
        </span>
        {#if recipe.custom_flags?.trim()}
          <button type="button" class="btn-link" style="font-size:10.5px;" onclick={() => setRecipe('custom_flags', null)}>Clear</button>
        {/if}
      </div>
      <input
        id={id('inp-custom-flags')}
        type="text"
        class="full-input mono"
        style="font-size:11px;"
        placeholder='e.g. -vf "scale=-2:1080" -c:a aac -b:a 128k'
        value={recipe.custom_flags ?? ''}
        onchange={(event) => {
          const cleaned = event.currentTarget.value.trim();
          setRecipe('custom_flags', cleaned ? cleaned : null);
        }}
      />
      <div class="flag-chip-row">
        {#each QUICK_CUSTOM_FLAGS as item (item.flag)}
          {@const active = hasCustomFlag(item.flag)}
          <button
            type="button"
            class="flag-chip"
            class:active={active}
            onclick={() => toggleCustomFlag(item.flag)}
            title={item.flag}
          >
            {active ? '✓' : '+'} {item.label}
          </button>
        {/each}
      </div>
      <select
        id={id('sel-common-flags')}
        class="full-input"
        aria-label="Add common FFmpeg flag"
        value=""
        onchange={(event) => {
          const val = event.currentTarget.value;
          event.currentTarget.value = '';
          if (val) toggleCustomFlag(val);
        }}
      >
        <option value="">Add common flag…</option>
        {#each COMMON_CUSTOM_FLAGS as item (item.flag)}
          <option value={item.flag}>
            {hasCustomFlag(item.flag) ? '✓ ' : '+ '}{item.label} ({item.flag})
          </option>
        {/each}
      </select>
      {@render customFlagsHelpBox()}
    </div>
  </div>

  {#if recipe.family === 'remux'}
    <div class="field-block">
      <span class="field-label">Container</span>
      <SegmentedControl
        variant="grid"
        columns={2}
        ariaLabel="Container Format"
        options={[
          { value: 'mkv', label: 'MKV' },
          { value: 'mp4', label: 'MP4' },
        ]}
        value={recipe.container}
        onchange={(v) => setRecipe('container', v as EncodeRecipe['container'])}
      />
    </div>
  {/if}

  <div class="field-block">
    <div class="setup-row-between" style="gap:6px;">
      <span class="field-label" style="display:inline-flex;align-items:center;white-space:nowrap;">
        <span>Gated Video &amp; Compatibility</span>
        <button type="button" class="help-q-btn" data-help-toggle={id('help-compat-box')} aria-expanded={Boolean(help['compat'])} class:active={help['compat']} onclick={() => help['compat'] = !help['compat']} title="How gated video compatibility settings work">?</button>
      </span>
    </div>
    <div class="sidebar-panel-stack" style="gap:6px;">
      <SwitchRow
        variant="card"
        id={id('chk-compat-force-override')}
        title="Allow compatibility fallbacks"
        subtitle="May use the first video angle, convert or omit incompatible tracks. Safety checks still apply."
        checked={Boolean(compat.force_override_gates)}
        onchange={(checked) => setCompat((ov) => { ov.force_override_gates = checked; })}
      />
      {#if recipe.family !== 'remux'}
        <SwitchRow
          variant="card"
          id={id('chk-compat-deinterlace')}
          title="Allow Deinterlace (bwdif)"
          subtitle="Deinterlace interlaced sources first (before scale & denoise)"
          checked={Boolean(compat.allow_deinterlace)}
          onchange={(checked) => setCompat((ov) => { ov.allow_deinterlace = checked; })}
        />
        <SwitchRow
          variant="card"
          id={id('chk-compat-pixfmt')}
          title="Convert Pixel Format → 4:2:0"
          subtitle="Allow 4:2:2 / 4:4:4 / legacy pixel formats"
          checked={Boolean(compat.allow_pix_fmt_convert)}
          onchange={(checked) => setCompat((ov) => { ov.allow_pix_fmt_convert = checked; })}
        />
        <div class="field-block" style="gap:4px;">
          <span class="field-label">HDR Handling</span>
          <SegmentedControl
            variant="grid"
            columns={3}
            ariaLabel="HDR Handling"
            options={[
              { value: 'gate', label: 'Gate (Ask)', title: 'Pause HDR videos for per-file decision' },
              { value: 'sdr', label: 'HDR → SDR', title: 'Tonemap HDR to Rec.709 SDR automatically' },
              { value: 'hdr', label: 'Allow HDR', title: 'Encode 10-bit HDR / wide-gamut directly' },
            ]}
            value={hdrMode}
            onchange={(v) => setCompat((ov) => {
              ov.tonemap_hdr_to_sdr = v === 'sdr';
              ov.allow_hdr_encode = v === 'hdr';
            })}
          />
        </div>
      {/if}
      {#if recipe.container === 'mp4'}
        <SwitchRow
          variant="card"
          id={id('chk-compat-mp4-aac')}
          title="MP4 Audio → AAC"
          subtitle="Transcode MP4-incompatible audio tracks to AAC"
          checked={compat.allow_mp4_audio_aac_fallback}
          onchange={(checked) => setCompat((ov) => { ov.allow_mp4_audio_aac_fallback = checked; })}
        />
        <SwitchRow
          variant="card"
          id={id('chk-compat-mp4-sub')}
          title="MP4 Subs → mov_text"
          subtitle="Convert text subtitles to MP4 mov_text"
          checked={compat.allow_mp4_sub_mov_text_fallback}
          onchange={(checked) => setCompat((ov) => { ov.allow_mp4_sub_mov_text_fallback = checked; })}
        />
        <SwitchRow
          variant="card"
          id={id('chk-compat-mp4-omit')}
          title="Omit Incompatible MP4 Tracks"
          subtitle="Drop tracks that cannot be muxed into MP4"
          checked={compat.omit_incompatible_tracks}
          onchange={(checked) => setCompat((ov) => { ov.omit_incompatible_tracks = checked; })}
        />
      {/if}
    </div>
    {@render compatHelpBox()}
  </div>


{/if}

<style>
  .rc-modal-question { flex: none; width: 15px; height: 15px; min-width: 15px; min-height: 15px; font-size: 10px; line-height: 1; margin-inline-start: 4px; }
  .rc-denoise-comparison { width: 100%; table-layout: fixed; border-collapse: collapse; }
  .rc-denoise-comparison th, .rc-denoise-comparison td {
    padding: 6px 5px;
    text-align: start;
    vertical-align: top;
    overflow-wrap: anywhere;
    border-bottom: 1px solid var(--border);
  }
  .rc-denoise-comparison th:first-child { width: 22%; }
  .rc-denoise-comparison th:nth-child(2) { width: 43%; }
  .rc-denoise-comparison td { color: var(--text-muted); }
  .rc-denoise-note { margin: 7px 0 0; color: var(--text-muted); }
  .preset-actions {
    display: grid;
    min-width: 0;
    grid-template-columns: minmax(0, 1fr) auto auto;
    align-items: center;
    gap: 4px;
  }
  .preset-actions select { min-width: 0; width: 100%; }
  .rc-cards-stack {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .rc-card {
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--surface-2);
    overflow: hidden;
  }
  .rc-card-head {
    width: 100%;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 9px 13px;
    border: none;
    background: transparent;
    color: var(--text);
    cursor: default;
    text-align: left;
    transition: background 120ms ease;
  }
  .rc-card-head:hover {
    background: color-mix(in srgb, var(--text) 4%, transparent);
  }
  .rc-card-head-left {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
  }
  .rc-chevron {
    flex-shrink: 0;
    color: var(--muted);
    transition: transform 140ms ease;
  }
  .rc-chevron.collapsed {
    transform: rotate(-90deg);
  }
  .rc-card-title {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text);
    white-space: nowrap;
  }
  .rc-card-summary {
    font-size: 11px;
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 60%;
  }
  .rc-card-summary.is-ok {
    color: var(--ok);
  }
  .rc-card-body {
    border-top: 1px solid var(--border-subtle);
    padding: 2px 13px;
    display: flex;
    flex-direction: column;
  }
  .rc-setting-row {
    padding: 10px 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .rc-setting-row + .rc-setting-row {
    border-top: 1px solid var(--border-subtle);
  }
  .rc-row-main {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
  }
  .rc-row-main.rc-row-align-top {
    align-items: flex-start;
  }
  .rc-row-info {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .rc-row-title {
    display: inline-flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 2px;
    font-size: 12.5px;
    font-weight: 500;
    color: var(--text);
    line-height: 1.3;
  }
  .rc-row-desc {
    font-size: 11px;
    color: var(--muted);
    line-height: 1.35;
  }
  .rc-row-ctrl {
    flex-shrink: 0;
  }
  .rc-ctrl-sm {
    width: 204px;
  }
  .rc-ctrl-wide {
    width: 316px;
  }
  .rc-ctrl-stack {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .rc-ctrl-inline {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .rc-slider-line {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .rc-slider-line input[type='range'] {
    flex: 1;
    min-width: 0;
  }
  .rc-flags-tools {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
  }
  .rc-sub-switch {
    padding-top: 4px;
    border-top: 1px dashed var(--border-subtle);
  }
  .rc-card-body :global(.settings-toggle-row) {
    padding: 0;
    border: none;
    background: transparent;
  }
</style>
