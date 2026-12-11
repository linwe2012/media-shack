<script lang="ts">
  import type { CompatOverrides, EncodeRecipe, NamedPreset } from '../app-domain';
  import { applyCodecDefaults, normalizeCompatOverrides, recipesMatchExactly } from './recipe';
  import SwitchRow from '../components/SwitchRow.svelte';
  import SegmentedControl from '../components/SegmentedControl.svelte';

  interface Props {
    recipe: EncodeRecipe;
    compatOverrides?: Partial<CompatOverrides> | null;
    presets?: NamedPreset[];
    idPrefix?: string;
    includeHiddenSelects?: boolean;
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
    const matches = presets.filter((preset) => recipesMatchExactly(effective, preset.recipe));
    if (matches.length === 0) return null;
    return matches.find((preset) => preset.name === recipe.preset_name) ?? matches[0];
  });
  const selectedNamedPreset = $derived(matchedPreset?.id ?? '');

  let help = $state<Record<string, boolean>>({});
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

{#if includeHiddenSelects}
  <select id="sel-family" class="hidden" value={recipe.family}><option value="archive">Archive</option><option value="remux">Remux</option></select>
  <select id="sel-variant" class="hidden" value={recipe.variant}><option value="balanced">Balanced</option><option value="best">Best</option></select>
  <select id="sel-codec" class="hidden" value={recipe.codec}><option value="hevc">HEVC</option><option value="av1">AV1</option></select>
  <select id="sel-container" class="hidden" value={recipe.container}><option value="mkv">MKV</option><option value="mp4">MP4</option></select>
{/if}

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
        <label for={id('inp-crf')} style="cursor:pointer;">Constant Quality (CRF <span id={id('lbl-crf-range')}>0–{crfMax}</span>)</label>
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
    <div id={id('help-crf-box')} class="help-tip-box" class:hidden={!help['crf']}>
      {#if av1}
        <strong>AV1 (SVT-AV1) CRF guide:</strong><br>20–24: Archival · 25–29: Balanced · 30–34: Compact
      {:else}
        <strong>HEVC (x265) CRF guide:</strong><br>16–18: Archival · 19–21: Balanced · 22–24: Compact
      {/if}
    </div>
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
    <div id={id('help-effort-box')} class="help-tip-box" class:hidden={!help['effort']}>
      <strong>Encoding Effort</strong><br>At the same CRF, more effort spends more CPU time to produce a smaller file.
      {#each efforts as effort (effort.key)}<br>• <strong>{effort.label}:</strong> {effort.title}{/each}
    </div>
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
    <div id={id('help-max-res-box')} class="help-tip-box" class:hidden={!help['maxres']}>
      <strong>Max Resolution (Downsample only):</strong><br>Caps the video's short edge (e.g. 4K 3840×2160 → 1920×1080) using Lanczos scaling. Never upscales.
    </div>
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
    <div id={id('help-transform-box')} class="help-tip-box" class:hidden={!help['transform']}>
      <strong>Rotate / Flip (<code>-vf</code>):</strong> Bakes orientation changes into encoded pixels and clears input rotation tags.
    </div>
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
    <div id={id('help-tune-box')} class="help-tip-box" class:hidden={!help['tune']}>
      <strong>HEVC Fine-Tuning (libx265):</strong><br>• <strong>Animation</strong> (`-tune animation`): flat cel colors &amp; crisp line art.<br>• <strong>AQ 3</strong> (`aq-mode=3`): shifts extra bits into dark shadows &amp; smooth areas.
    </div>
  </div>

  <div class="field-block" class:hidden={!av1}>
    <div class="setup-row-between" style="gap:6px;">
      <span class="field-label" style="display:inline-flex;align-items:center;white-space:nowrap;">
        <label for={id('inp-film-grain')} style="cursor:pointer;">Film Grain Synthesis (FGS)</label>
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
        style={preDenoiseActive ? 'padding-top:4px;opacity:0.65;cursor:not-allowed;' : 'padding-top:4px;cursor:pointer;'}
        disabled={preDenoiseActive}
        checked={!preDenoiseActive && (recipe.film_grain_denoise ?? true)}
        onchange={(checked) => setRecipe('film_grain_denoise', checked)}
      />
    {/if}
    <div id={id('help-fgs-box')} class="help-tip-box" class:hidden={!help['fgs']}>
      <strong>AV1 Film Grain Synthesis (<code>-svtav1-params</code>):</strong> Removes random grain before encoding for smaller files, then re-applies synthetic grain on playback. Automatically sets <code>film-grain-denoise=0</code> when Pre-Encode Denoise is active.
    </div>
  </div>

  <div class="field-block" class:hidden={av1}>
    <div class="setup-row-between" style="gap:6px;">
      <span class="field-label" style="display:inline-flex;align-items:center;white-space:nowrap;">
        <label for={id('inp-hevc-denoise')} style="cursor:pointer;">Noise Reduction (Denoise)</label>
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
    <div id={id('help-hevc-nr-box')} class="help-tip-box" class:hidden={!help['hevc_nr']}>
      <strong>H.265 Noise Reduction (<code>nr-inter / nr-intra</code>):</strong> libx265 built-in DCT denoiser (0–2000).
    </div>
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
    <div id={id('help-vf-denoise-box')} class="help-tip-box" class:hidden={!help['vf_denoise']}>
      <strong>Pre-Encode Video Denoise (<code>-vf</code>):</strong> Runs after deinterlace/scale/tonemap and before encoding. Automatically sets AV1 <code>film-grain-denoise=0</code> to avoid double denoising.
    </div>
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
          <label for={id('chk-ten-bit')} style="cursor:pointer;">10-bit Color Depth</label>
          <button type="button" class="help-q-btn" data-help-toggle={id('help-tenbit-box')} aria-expanded={Boolean(help['tenbit'])} class:active={help['tenbit']} onclick={() => help['tenbit'] = !help['tenbit']} title="What does 10-bit Color Depth ON vs OFF do?">?</button>
        </span>
      {/snippet}
    </SwitchRow>
    <div id={id('help-tenbit-box')} class="help-tip-box" class:hidden={!help['tenbit']}>
      <strong>10-bit Color Depth:</strong> Encodes in <code>yuv420p10le</code> for smoother gradients vs 8-bit <code>yuv420p</code>.
    </div>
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
          <label for={id('chk-tolerant-decode')} style="cursor:pointer;">Tolerant Decode</label>
          <button type="button" class="help-q-btn" data-help-toggle={id('help-tolerant-box')} aria-expanded={Boolean(help['tolerant'])} class:active={help['tolerant']} onclick={() => help['tolerant'] = !help['tolerant']} title="What does Tolerant Decode do?">?</button>
        </span>
      {/snippet}
    </SwitchRow>
    <div id={id('help-tolerant-box')} class="help-tip-box" class:hidden={!help['tolerant']}>
      <strong>Tolerant Decode:</strong> Omits <code>-xerror</code> and adds <code>-err_detect ignore_err -fflags +discardcorrupt+genpts</code> to skip corrupt frames.
    </div>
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
    <div id={id('help-custom-flags-box')} class="help-tip-box" class:hidden={!help['custom_flags']}>
      <strong>Custom FFmpeg Output Flags:</strong> Appended to the FFmpeg output command and saved with presets/profiles.
    </div>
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
      title="Force Override All Gates (Never Block)"
      subtitle="Bypass all video/container gates automatically (auto-deinterlace, 4:2:0, HDR, MP4 fallbacks)"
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
  <div id={id('help-compat-box')} class="help-tip-box" class:hidden={!help['compat']}>
    <strong>Gated Video &amp; Compatibility:</strong> Applies to all queued jobs and saves with presets. Enable <strong>Force Override All Gates</strong> to never block any video.<br>• <strong>Filter order:</strong> <code>bwdif</code> deinterlace always runs <strong>first</strong>, before max-resolution scaling, HDR→SDR tonemapping, pre-encode denoise, and rotate/flip.
  </div>
</div>

{#if onChoosePreset}
  <div class="field-block">
    <span class="field-label">Saved Presets</span>
    <div class="inline-row">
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
    {#if matchedPreset}
      <div class="muted" style="font-size:11px;color:var(--ok);margin-top:4px;">✓ Matches saved preset <strong>{matchedPreset.name}</strong></div>
    {:else if recipe.preset_name}
      <div class="muted" style="font-size:11px;margin-top:4px;">Based on preset <strong>{recipe.preset_name}</strong> (modified)</div>
    {/if}
  </div>
{/if}
