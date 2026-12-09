<script lang="ts">
  import type { EncodeRecipe, OutputConfig } from '../app-domain';
  import type { QueueSettingsPatch } from './setup-types';
  import { applyCodecDefaults, recipesMatchExactly } from './recipe';
  import { chromeState, showToast } from '../chrome/chrome.svelte';
  import { formatBytes } from '../format-media';

  const setup = $derived(chromeState.queueSetup);
  const queue = $derived(setup?.queue);
  const recipe = $derived(queue?.recipe);
  const output = $derived(queue?.output_config);
  const replacing = $derived(output?.mode === 'replace_original');
  const av1 = $derived(recipe?.codec === 'av1');
  const crfMax = $derived(av1 ? 63 : 51);
  const space = $derived(setup?.volume);
  const diskPercent = $derived(space?.total_bytes ? Math.min(100, Math.max(4, Math.round(100 * (space.total_bytes - space.free_bytes) / space.total_bytes))) : 0);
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
  let applying = $state(false);
  let advanced = $state(false);
  let help = $state<Record<string, boolean>>({});
  let crfDraft = $state<number>();
  const matchedPreset = $derived.by(() => {
    if (!recipe || !setup?.presets?.length) return null;
    const matches = setup.presets.filter((preset) => recipesMatchExactly(recipe, preset.recipe));
    if (matches.length === 0) return null;
    return matches.find((preset) => preset.name === recipe.preset_name) ?? matches[0];
  });
  const selectedNamedPreset = $derived(matchedPreset?.id ?? '');
  const advancedSummary = $derived(queue
    ? `${queue.priority} · ${queue.keep_awake ? 'Keep awake' : 'Allow sleep'} · ${queue.error_policy === 'continue' ? 'Continue on error' : 'Pause on error'}`
    : 'Background · Keep awake · Continue on error');
  const cleanupPolicyHint = $derived(
    queue?.cleanup_policy === 'trash_after_each_file'
      ? 'Auto-moves verified originals to OS Trash after each encode'
      : queue?.cleanup_policy === 'review_after_completion'
        ? 'Keeps source files and prompts you to compare & clean up later'
        : 'Keeps source files untouched on disk',
  );

  $effect(() => { crfDraft = recipe?.crf ?? 20; });

  async function run(action: () => unknown) {
    try {
      await action();
    } catch (error) {
      showToast(String(error), 'warn');
    }
  }

  function update(change: (patch: QueueSettingsPatch) => void) {
    return run(() => setup?.update(change));
  }

  function setRecipe<K extends keyof EncodeRecipe>(key: K, value: EncodeRecipe[K]) {
    return update(({ recipe }) => {
      recipe[key] = value;
      if (key === 'family' || key === 'codec' || key === 'variant') applyCodecDefaults(recipe);
    });
  }

  function commitCrf(value: string) {
    const crf = Math.min(crfMax, Math.max(0, Number(value) || 0));
    crfDraft = crf;
    return setRecipe('crf', crf);
  }

  function setOutput<K extends keyof OutputConfig>(key: K, value: OutputConfig[K]) {
    return update(({ output_config }) => { output_config[key] = value; });
  }


  function resetRecipe() {
    return update(({ recipe }) => {
      recipe.tune = null;
      recipe.aq_mode = null;
      recipe.film_grain = null;
      recipe.film_grain_denoise = true;
      recipe.hevc_denoise = null;
      recipe.denoise_filter = 'off';
      recipe.video_transform = 'none';
      recipe.max_height = null;
      recipe.tolerant_decode = false;
      applyCodecDefaults(recipe);
    });
  }

  function setFilmGrain(value: number) {
    const clamped = Math.min(50, Math.max(0, Math.round(value) || 0));
    return update(({ recipe }) => {
      recipe.film_grain = clamped > 0 ? clamped : null;
      if (recipe.film_grain_denoise === undefined) recipe.film_grain_denoise = true;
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
    return Boolean(recipe?.custom_flags && recipe.custom_flags.includes(flag));
  }

  function toggleCustomFlag(flag: string) {
    const cur = (recipe?.custom_flags ?? '').trim();
    const next = cur.includes(flag)
      ? cur.replace(flag, '').replace(/\s+/g, ' ').trim()
      : (cur ? `${cur} ${flag}` : flag);
    return setRecipe('custom_flags', next || null);
  }

  function setHevcDenoise(value: number) {
    const clamped = Math.min(2000, Math.max(0, Math.round(value) || 0));
    return update(({ recipe }) => {
      recipe.hevc_denoise = clamped > 0 ? clamped : null;
    });
  }

  async function animePreset() {
    try {
      await setup?.update(({ recipe }) => {
        recipe.codec = 'hevc';
        recipe.tune = 'animation';
        recipe.ten_bit = true;
        recipe.aq_mode = 3;
        if (recipe.crf > 21) recipe.crf = 19;
      });
      showToast('Applied Anime 10-bit HEVC tuning.', 'success');
    } catch (error) {
      showToast(String(error), 'warn');
    }
  }

  async function applyWaiting() {
    if (applying || !setup?.waitingLabel) return;
    applying = true;
    try {
      await run(setup.applyWaiting);
    } finally {
      applying = false;
    }
  }

  function useSavingsPreset(mb: number) {
    return update((patch) => {
      patch.min_savings_enabled = true;
      patch.min_savings_pct = 5;
      patch.min_savings_mb = mb;
    });
  }
</script>

<div id="panel-queue-setup" class="sidebar-panel-stack">
  <div class="setup-card">
    <div class="setup-card-head">
      <span class="setup-kicker">Workflow Profile</span>
      <button id="btn-profile-menu" class="btn-link" onclick={() => setup?.manageProfiles()} type="button">Save / Manage</button>
    </div>
    <select id="sel-profile" class="full-input" value={queue?.profile_id ?? ''} aria-label="Workflow Profile" onchange={(event) => { const id = event.currentTarget.value; void run(() => setup?.selectProfile(id)); }}>
      <option value="">Custom / Queue Settings</option>
      {#each setup?.profiles ?? [] as profile (profile.id)}
        <option value={profile.id}>{profile.name}</option>
      {/each}
    </select>
    <div class="setup-row-between">
      <span id="lbl-apply-waiting-hint" class="muted" style="font-size:11px;">{setup?.waitingLabel ? "Updates already-queued waiting items" : "Used automatically when adding to Queue"}</span>
      <button id="btn-apply-waiting" class="accent-pill-btn" class:hidden={!setup?.waitingLabel} disabled={applying || !setup?.waitingLabel} type="button" onclick={applyWaiting}>{applying ? "Applying…" : setup?.waitingLabel}</button>
    </div>
  </div>

  <div class="setup-card">
    <div class="setup-card-head">
      <span class="setup-kicker">Encoding Recipe</span>
      <span class="inline-row">
        <span id="badge-custom" class="badge badge-warn" class:hidden={!recipe?.is_custom}>Custom</span>
        <button id="btn-reset-preset" class="btn-link" onclick={resetRecipe} class:hidden={!recipe?.is_custom} type="button">Reset</button>
      </span>
    </div>

    <!-- Hidden synced selects for full compatibility -->
    <select id="sel-family" class="hidden" value={recipe?.family}><option value="archive">Archive</option><option value="remux">Remux</option></select>
    <select id="sel-variant" class="hidden" value={recipe?.variant}><option value="balanced">Balanced</option><option value="best">Best</option></select>
    <select id="sel-codec" class="hidden" value={recipe?.codec}><option value="hevc">HEVC</option><option value="av1">AV1</option></select>
    <select id="sel-container" class="hidden" value={recipe?.container}><option value="mkv">MKV</option><option value="mp4">MP4</option></select>

    <div class="field-block">
      <span class="field-label">Mode</span>
      <div class="seg-grid-2" data-seg="family" role="group" aria-label="Encoding Mode">
        <button type="button" data-val="archive" class="seg-btn" class:active={recipe?.family === "archive"} aria-pressed={recipe?.family === "archive"} onclick={() => setRecipe("family", "archive")}>Archive</button>
        <button type="button" data-val="remux" class="seg-btn" class:active={recipe?.family === "remux"} aria-pressed={recipe?.family === "remux"} onclick={() => setRecipe("family", "remux")}>Remux</button>
      </div>
    </div>

    <div id="wrap-encode-controls" class="sidebar-panel-stack" class:hidden={recipe?.family === "remux"}>
      <div class="seg-pair-grid">
        <div class="field-block">
          <span class="field-label">Codec</span>
          <div class="seg-grid-2" data-seg="codec" role="group" aria-label="Video Codec">
            <button type="button" data-val="hevc" class="seg-btn" class:active={recipe?.codec === "hevc"} aria-pressed={recipe?.codec === "hevc"} onclick={() => setRecipe("codec", "hevc")}>HEVC</button>
            <button type="button" data-val="av1" class="seg-btn" class:active={recipe?.codec === "av1"} aria-pressed={recipe?.codec === "av1"} onclick={() => setRecipe("codec", "av1")}>AV1</button>
          </div>
        </div>
        <div class="field-block">
          <span class="field-label">Container</span>
          <div class="seg-grid-2" data-seg="container" role="group" aria-label="Container Format">
            <button type="button" data-val="mkv" class="seg-btn" class:active={recipe?.container === "mkv"} aria-pressed={recipe?.container === "mkv"} onclick={() => setRecipe("container", "mkv")}>MKV</button>
            <button type="button" data-val="mp4" class="seg-btn" class:active={recipe?.container === "mp4"} aria-pressed={recipe?.container === "mp4"} onclick={() => setRecipe("container", "mp4")}>MP4</button>
          </div>
        </div>
      </div>

      <div class="field-block">
        <span class="field-label">Preset Tier</span>
        <div class="seg-grid-2" data-seg="variant" role="group" aria-label="Preset Tier">
          <button type="button" data-val="balanced" class="seg-btn" class:active={recipe?.variant === "balanced"} aria-pressed={recipe?.variant === "balanced"} onclick={() => setRecipe("variant", "balanced")}>Balanced</button>
          <button type="button" data-val="best" class="seg-btn" class:active={recipe?.variant === "best"} aria-pressed={recipe?.variant === "best"} onclick={() => setRecipe("variant", "best")}>Best</button>
        </div>
      </div>

      <div class="field-block">
        <div class="setup-row-between">
          <span class="field-label" style="display:inline-flex;align-items:center;">
            <label for="inp-crf" style="cursor:pointer;">Constant Quality (CRF <span id="lbl-crf-range">0–{crfMax}</span>)</label>
            <button type="button" class="help-q-btn" data-help-toggle="help-crf-box" aria-expanded={Boolean(help["help-crf-box"])} class:active={help["help-crf-box"]} onclick={() => help["help-crf-box"] = !help["help-crf-box"]} title="Which CRF number should I choose?">?</button>
          </span>
          <input id="inp-crf" class="crf-num-pill" type="number" min="0" max={crfMax} step="1" bind:value={crfDraft} onchange={(event) => commitCrf(event.currentTarget.value)} />
        </div>
        <input id="rng-crf" type="range" aria-label="Constant Quality CRF slider" min="0" max={crfMax} step="1" bind:value={crfDraft} onchange={(event) => commitCrf(event.currentTarget.value)} class="crf-range-full" style={`--range-pct:${Math.round(((crfDraft ?? 20) / crfMax) * 100)}%`} />
        <div class="crf-hints"><span>Higher quality</span><span>Smaller file</span></div>
        <div id="help-crf-box" class="help-tip-box" class:hidden={!help["help-crf-box"]}>
          {#if av1}
            <strong>AV1 (SVT-AV1) CRF guide:</strong><br>20–24: Archival · 25–29: Balanced · 30–34: Compact
          {:else}
            <strong>HEVC (x265) CRF guide:</strong><br>16–18: Archival · 19–21: Balanced · 22–24: Compact
          {/if}
        </div>
      </div>

      <div id="adv-encode-fields" class="field-block">
        <span class="field-label" style="display:inline-flex;align-items:center;">
          <span>Encoding Effort</span>
          <button type="button" class="help-q-btn" data-help-toggle="help-effort-box" aria-expanded={Boolean(help["help-effort-box"])} class:active={help["help-effort-box"]} onclick={() => help["help-effort-box"] = !help["help-effort-box"]} title="What does Encoding Effort change?">?</button>
        </span>
        <div id="effort-pills" class="seg-grid-4" role="group" aria-label="Encoding Effort">
          {#each efforts as effort (effort.key)}
            <button type="button" class="seg-btn" class:active={recipe?.effort === effort.key} aria-pressed={recipe?.effort === effort.key} title={effort.title} onclick={() => setRecipe("effort", effort.key)}>{effort.label}</button>
          {/each}
        </div>
        <div class="crf-hints"><span>Faster encode</span><span>Smaller file (more CPU time)</span></div>
        <select id="sel-effort" class="hidden" value={recipe?.effort}>
          {#each efforts as effort (effort.key)}<option value={effort.key}>{effort.key}</option>{/each}
        </select>
        <div id="help-effort-box" class="help-tip-box" class:hidden={!help["help-effort-box"]}>
          <strong>Encoding Effort</strong><br>At the same CRF, more effort spends more CPU time to produce a smaller file.
          {#each efforts as effort (effort.key)}<br>• <strong>{effort.label}:</strong> {effort.title}{/each}
        </div>
      </div>

      <div class="field-block">
        <span class="field-label" style="display:inline-flex;align-items:center;">
          <span>Max Resolution</span>
          <button type="button" class="help-q-btn" data-help-toggle="help-max-res-box" aria-expanded={Boolean(help["help-max-res-box"])} class:active={help["help-max-res-box"]} onclick={() => help["help-max-res-box"] = !help["help-max-res-box"]} title="How does Max Resolution downsampling work?">?</button>
        </span>
        <div class="seg-grid-3" role="group" aria-label="Max Resolution">
          {#each [{ v: null, l: "Original" }, { v: 2160, l: "2160p" }, { v: 1440, l: "1440p" }, { v: 1080, l: "1080p" }, { v: 720, l: "720p" }, { v: 480, l: "480p" }] as opt (opt.l)}
            {@const curMax = (recipe?.max_height ?? 0) > 0 ? recipe?.max_height : null}
            <button type="button" class="seg-btn" class:active={curMax === opt.v} aria-pressed={curMax === opt.v} onclick={() => setRecipe("max_height", opt.v)}>{opt.l}</button>
          {/each}
        </div>
        <div id="help-max-res-box" class="help-tip-box" class:hidden={!help["help-max-res-box"]}>
          <strong>Max Resolution (Downsample only):</strong><br>Caps the video's short edge (e.g. 4K 3840×2160 → 1920×1080, or portrait 2160×3840 → 1080×1920) using high-quality Lanczos scaling. Videos already at or below the cap are never upscaled.
        </div>
      </div>

      <div class="field-block">
        <span class="field-label" style="display:inline-flex;align-items:center;">
          <span>Rotate / Flip</span>
          <button type="button" class="help-q-btn" data-help-toggle="help-transform-box" aria-expanded={Boolean(help["help-transform-box"])} class:active={help["help-transform-box"]} onclick={() => help["help-transform-box"] = !help["help-transform-box"]} title="How video rotation and flipping work">?</button>
        </span>
        <div class="seg-grid-3" role="group" aria-label="Rotate or Flip Video">
          {#each [
            { v: "none" as const, l: "Off", t: "Keep original orientation" },
            { v: "rotate_90_cw" as const, l: "90° CW", t: "Rotate 90° clockwise (transpose=1)" },
            { v: "rotate_180" as const, l: "180°", t: "Rotate 180° upside-down (hflip,vflip)" },
            { v: "rotate_90_ccw" as const, l: "90° CCW", t: "Rotate 90° counter-clockwise (transpose=2)" },
            { v: "flip_horizontal" as const, l: "Flip H", t: "Mirror horizontally left-to-right (hflip)" },
            { v: "flip_vertical" as const, l: "Flip V", t: "Flip vertically top-to-bottom (vflip)" },
          ] as opt (opt.v)}
            <button type="button" class="seg-btn" class:active={(recipe?.video_transform ?? "none") === opt.v} aria-pressed={(recipe?.video_transform ?? "none") === opt.v} title={opt.t} onclick={() => setRecipe("video_transform", opt.v)}>{opt.l}</button>
          {/each}
        </div>
        <div id="help-transform-box" class="help-tip-box" class:hidden={!help["help-transform-box"]}>
          <strong>Rotate / Flip (<code>-vf</code>):</strong><br>Bakes orientation changes into the encoded pixels (and clears input rotation tags so players never double-rotate). Works in 15s Sample Preview as well.<br>• <strong>90° CW:</strong> <code>transpose=1</code> · <strong>180°:</strong> <code>hflip,vflip</code> · <strong>90° CCW:</strong> <code>transpose=2</code> · <strong>Flip H/V:</strong> <code>hflip</code> / <code>vflip</code>.
        </div>
      </div>

      <div class="field-block" class:hidden={av1}>
        <div class="setup-row-between" style="gap:6px;">
          <span class="field-label" style="display:inline-flex;align-items:center;white-space:nowrap;">
            <span>Fine-Tuning</span>
            <button type="button" class="help-q-btn" data-help-toggle="help-tune-box" aria-expanded={Boolean(help["help-tune-box"])} class:active={help["help-tune-box"]} onclick={() => help["help-tune-box"] = !help["help-tune-box"]} title="What do Content Tune and AQ control?">?</button>
          </span>
          <button type="button" id="btn-anime-preset-quick" onclick={animePreset} class="accent-pill-btn" class:hidden={av1} style="padding:2px 8px;font-size:10.5px;white-space:nowrap;" title="Sets Tune: Animation + 10-bit + AQ Mode 3">Anime Preset</button>
        </div>
        <div class="seg-pair-grid">
          <select id="sel-tune" aria-label="Content Tune" onchange={(event) => setRecipe("tune", event.currentTarget.value || null)} class="full-input" disabled={av1} value={av1 ? "" : recipe?.tune ?? ""}>
            <option value="">Tune: Default</option>
            <option value="animation">Tune: Anime</option>
            <option value="grain">Tune: Film / Grain</option>
            <option value="fastdecode">Tune: Fast Decode</option>
          </select>
          <select id="sel-aq-mode" aria-label="Adaptive Quantization Mode" onchange={(event) => setRecipe("aq_mode", Number(event.currentTarget.value) || null)} class="full-input" disabled={av1} value={av1 || !recipe?.aq_mode ? "" : String(recipe.aq_mode)} title="Adaptive Quantization bit allocation">
            <option value="">AQ: Default</option>
            <option value="3">AQ 3: Dark/Flat</option>
            <option value="1">AQ 1: Uniform</option>
          </select>
        </div>
        <div id="help-tune-box" class="help-tip-box" class:hidden={!help["help-tune-box"]}>
          <strong>HEVC Fine-Tuning (libx265):</strong><br>• <strong>Animation</strong> (`-tune animation`): tunes deblocking and B-frames for flat cel colors and crisp line art.<br>• <strong>AQ 3</strong> (`aq-mode=3`): shifts extra bits into dark shadows &amp; smooth areas where banding shows up first.<br>• <strong>Film / Grain</strong> retains organic noise; <strong>Fast Playback</strong> eases decode load.
        </div>
      </div>

      <div class="field-block" class:hidden={!av1}>
        <div class="setup-row-between" style="gap:6px;">
          <span class="field-label" style="display:inline-flex;align-items:center;white-space:nowrap;">
            <label for="inp-film-grain" style="cursor:pointer;">Film Grain Synthesis (FGS)</label>
            <button type="button" class="help-q-btn" data-help-toggle="help-fgs-box" aria-expanded={Boolean(help["help-fgs-box"])} class:active={help["help-fgs-box"]} onclick={() => help["help-fgs-box"] = !help["help-fgs-box"]} title="What does AV1 Film Grain Synthesis do?">?</button>
          </span>
          <input id="inp-film-grain" class="crf-num-pill" type="number" min="0" max="50" step="1" value={recipe?.film_grain ?? 0} onchange={(event) => setFilmGrain(Number(event.currentTarget.value))} aria-label="AV1 Film Grain level (0 to 50)" />
        </div>
        <input id="rng-film-grain" class="full-range" type="range" min="0" max="50" step="1" value={recipe?.film_grain ?? 0} oninput={(event) => setFilmGrain(Number(event.currentTarget.value))} aria-label="AV1 Film Grain level slider (0 to 50)" />
        <div class="seg-grid-6" style="display:grid;grid-template-columns:repeat(6,minmax(0,1fr));gap:3px;" role="group" aria-label="AV1 Film Grain Synthesis presets">
          {#each [{ v: 0, l: "Off" }, { v: 4, l: "4" }, { v: 8, l: "8" }, { v: 15, l: "15" }, { v: 25, l: "25" }, { v: 40, l: "40" }] as opt (opt.v)}
            <button type="button" class="seg-btn" class:active={(recipe?.film_grain ?? 0) === opt.v} aria-pressed={(recipe?.film_grain ?? 0) === opt.v} title={opt.v === 0 ? "Disable Film Grain Synthesis" : `Set Film Grain Synthesis level to ${opt.v}`} onclick={() => setFilmGrain(opt.v)}>{opt.l}</button>
          {/each}
        </div>
        {#if (recipe?.film_grain ?? 0) > 0}
          {@const preDenoiseActive = (recipe?.denoise_filter ?? "off") !== "off"}
          <label class="check-row-card" style={preDenoiseActive ? "padding-top:4px;opacity:0.65;cursor:not-allowed;" : "padding-top:4px;cursor:pointer;"}>
            <div class="min-w-0">
              <div class="check-title">Denoise before encoding</div>
              <div class="check-sub">{preDenoiseActive ? "Auto-off (film-grain-denoise=0) while Pre-Encode Denoise is active" : "SVT-AV1 MCTF denoise + re-synthesize grain on decode"}</div>
            </div>
            <input id="chk-fgs-denoise" type="checkbox" class="switch-chk" disabled={preDenoiseActive} checked={!preDenoiseActive && (recipe?.film_grain_denoise ?? true)} onchange={(event) => setRecipe("film_grain_denoise", event.currentTarget.checked)} />
          </label>
        {/if}
        <div id="help-fgs-box" class="help-tip-box" class:hidden={!help["help-fgs-box"]}>
          <strong>AV1 Film Grain Synthesis (<code>-svtav1-params</code>):</strong><br>Ideal for older or noisy video. SVT-AV1 denoises the source (<code>film-grain-denoise=1</code>), encodes a clean picture at much lower bitrate, and re-synthesizes natural grain on playback (<code>film-grain=1..50</code>). Automatically sets <code>film-grain-denoise=0</code> when Pre-Encode Video Denoise is enabled to avoid double denoising.<br>• <strong>8:</strong> subtle modern/digital grain · <strong>15:</strong> older DVD/TV noise · <strong>25+:</strong> heavy vintage film grain.
        </div>
      </div>

      <div class="field-block" class:hidden={av1}>
        <div class="setup-row-between" style="gap:6px;">
          <span class="field-label" style="display:inline-flex;align-items:center;white-space:nowrap;">
            <label for="inp-hevc-denoise" style="cursor:pointer;">Noise Reduction (Denoise)</label>
            <button type="button" class="help-q-btn" data-help-toggle="help-hevc-nr-box" aria-expanded={Boolean(help["help-hevc-nr-box"])} class:active={help["help-hevc-nr-box"]} onclick={() => help["help-hevc-nr-box"] = !help["help-hevc-nr-box"]} title="What does H.265 Noise Reduction do?">?</button>
          </span>
          <input id="inp-hevc-denoise" class="crf-num-pill" style="width:56px;" type="number" min="0" max="2000" step="50" value={recipe?.hevc_denoise ?? 0} onchange={(event) => setHevcDenoise(Number(event.currentTarget.value))} aria-label="HEVC Noise Reduction strength (0 to 2000)" />
        </div>
        <div class="seg-grid-4" role="group" aria-label="H.265 Noise Reduction presets">
          {#each [{ v: 0, l: "Off" }, { v: 150, l: "Light" }, { v: 300, l: "Medium" }, { v: 600, l: "Strong" }] as opt (opt.v)}
            <button type="button" class="seg-btn" class:active={(recipe?.hevc_denoise ?? 0) === opt.v} aria-pressed={(recipe?.hevc_denoise ?? 0) === opt.v} onclick={() => setHevcDenoise(opt.v)}>{opt.l}</button>
          {/each}
        </div>
        <div id="help-hevc-nr-box" class="help-tip-box" class:hidden={!help["help-hevc-nr-box"]}>
          <strong>H.265 Noise Reduction (<code>-x265-params nr-inter / nr-intra</code>):</strong><br>HEVC equivalent for noisy or older video. Uses libx265's built-in DCT denoiser (0–2000) to suppress grain and save bitrate with minimal speed cost.<br>• <strong>150:</strong> light cleanup · <strong>300:</strong> moderate older footage · <strong>600+:</strong> strong denoising.
        </div>
      </div>

      <div class="field-block">
        <div class="setup-row-between" style="gap:6px;">
          <span class="field-label" style="display:inline-flex;align-items:center;white-space:nowrap;">
            <span>Pre-Encode Video Denoise</span>
            <button type="button" class="help-q-btn" data-help-toggle="help-vf-denoise-box" aria-expanded={Boolean(help["help-vf-denoise-box"])} class:active={help["help-vf-denoise-box"]} onclick={() => help["help-vf-denoise-box"] = !help["help-vf-denoise-box"]} title="What does Pre-Encode Video Denoise do?">?</button>
          </span>
        </div>
        <div class="seg-grid-2" role="group" aria-label="Pre-Encode Video Denoise presets">
          {#each [
            { v: "off" as const, l: "Off", t: "No pre-encode video denoise filter" },
            { v: "temporal" as const, l: "Temporal", t: "Adaptive temporal shimmer/crawl cleanup without softening edges (atadenoise)" },
            { v: "chroma_speckles" as const, l: "Chroma Speckles", t: "High-ISO / old-sensor random RGB speckles (hqdn3d=1.5:6:3:8)" },
            { v: "general" as const, l: "General", t: "Gentle spatial + temporal denoise that preserves skin/fabric detail (hqdn3d=1.5:2:4:5)" },
          ] as opt (opt.v)}
            <button type="button" class="seg-btn" class:active={(recipe?.denoise_filter ?? "off") === opt.v} aria-pressed={(recipe?.denoise_filter ?? "off") === opt.v} title={opt.t} onclick={() => setRecipe("denoise_filter", opt.v)}>{opt.l}</button>
          {/each}
        </div>
        <div id="help-vf-denoise-box" class="help-tip-box" class:hidden={!help["help-vf-denoise-box"]}>
          <strong>Pre-Encode Video Denoise (<code>-vf</code>):</strong><br>Runs before encoding (works with HEVC &amp; AV1, and automatically forces AV1 <code>film-grain-denoise=0</code> to prevent double denoising).<br>• <strong>Temporal (<code>atadenoise</code>):</strong> Stops frame-to-frame crawling and compression swimming without softening crisp edges.<br>• <strong>Chroma Speckles (<code>hqdn3d=1.5:6:3:8</code>):</strong> Targets random moving RGB speckles from high-ISO or older sensors while keeping luma sharp.<br>• <strong>General (<code>hqdn3d=1.5:2:4:5</code>):</strong> Gentle spatial + temporal cleanup that preserves skin and fabric texture.
        </div>
      </div>

      <div class="field-block">
        <div class="check-row-card" style="padding-top:2px;">
          <div class="min-w-0">
            <div class="check-title" style="display:inline-flex;align-items:center;">
              <label for="chk-ten-bit" style="cursor:pointer;">10-bit Color Depth</label>
              <button type="button" class="help-q-btn" data-help-toggle="help-tenbit-box" aria-expanded={Boolean(help["help-tenbit-box"])} class:active={help["help-tenbit-box"]} onclick={() => help["help-tenbit-box"] = !help["help-tenbit-box"]} title="What does 10-bit Color Depth ON vs OFF do?">?</button>
            </div>
            <div class="check-sub">On by default (HEVC Main 10 &amp; AV1)</div>
          </div>
          <input id="chk-ten-bit" onchange={(event) => setRecipe("ten_bit", event.currentTarget.checked)} type="checkbox" class="switch-chk" checked={recipe?.ten_bit ?? true} />
        </div>
        <div id="help-tenbit-box" class="help-tip-box" class:hidden={!help["help-tenbit-box"]}>
          <strong>10-bit Color Depth (default: ON):</strong><br>• <strong>On:</strong> Encodes in 10-bit (<code>yuv420p10le</code>, 1024 shades/channel) with smoother gradients, similar or slightly smaller files, and ~15–25% slower encoding.<br>• <strong>Off:</strong> Encodes in 8-bit (<code>yuv420p</code>, 256 shades/channel) for faster encoding and broader legacy player compatibility.
        </div>
      </div>

      <div class="field-block">
        <div class="check-row-card" style="padding-top:2px;">
          <div class="min-w-0">
            <div class="check-title" style="display:inline-flex;align-items:center;">
              <label for="chk-tolerant-decode" style="cursor:pointer;">Tolerant Decode</label>
              <button type="button" class="help-q-btn" data-help-toggle="help-tolerant-box" aria-expanded={Boolean(help["help-tolerant-box"])} class:active={help["help-tolerant-box"]} onclick={() => help["help-tolerant-box"] = !help["help-tolerant-box"]} title="What does Tolerant Decode do?">?</button>
            </div>
            <div class="check-sub">Skip corrupt input frames instead of aborting</div>
          </div>
          <input id="chk-tolerant-decode" onchange={(event) => setRecipe("tolerant_decode", event.currentTarget.checked)} type="checkbox" class="switch-chk" checked={Boolean(recipe?.tolerant_decode)} />
        </div>
        <div id="help-tolerant-box" class="help-tip-box" class:hidden={!help["help-tolerant-box"]}>
          <strong>Tolerant Decode (default: OFF):</strong><br>• <strong>Off:</strong> Strict mode (<code>-xerror</code>); aborts immediately on damaged H.264/HEVC packets so silent corruption is never missed.<br>• <strong>On:</strong> Omits <code>-xerror</code> and adds <code>-err_detect ignore_err -fflags +discardcorrupt+genpts</code> to conceal or skip corrupt frames and finish encoding the rest of the file.
        </div>
      </div>

      <div class="field-block">
        <div class="setup-row-between" style="gap:6px;">
          <span class="field-label" style="display:inline-flex;align-items:center;white-space:nowrap;">
            <label for="inp-custom-flags">Custom FFmpeg Flags</label>
            <button type="button" class="help-q-btn" data-help-toggle="help-custom-flags-box" aria-expanded={Boolean(help["help-custom-flags-box"])} class:active={help["help-custom-flags-box"]} onclick={() => help["help-custom-flags-box"] = !help["help-custom-flags-box"]} title="How custom FFmpeg output flags work">?</button>
          </span>
          {#if recipe?.custom_flags?.trim()}
            <button type="button" class="btn-link" style="font-size:10.5px;" onclick={() => setRecipe("custom_flags", null)}>Clear</button>
          {/if}
        </div>
        <input
          id="inp-custom-flags"
          type="text"
          class="full-input mono"
          style="font-size:11px;"
          placeholder='e.g. -vf "scale=-2:1080" -c:a aac -b:a 128k'
          value={recipe?.custom_flags ?? ""}
          onchange={(event) => {
            const cleaned = event.currentTarget.value.trim();
            setRecipe("custom_flags", cleaned ? cleaned : null);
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
          id="sel-common-flags"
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
        <div id="help-custom-flags-box" class="help-tip-box" class:hidden={!help["help-custom-flags-box"]}>
          <strong>Custom FFmpeg Output Flags:</strong><br>Type any FFmpeg output flags above, toggle a quick chip, or pick from the common flags dropdown (supports single/double quotes).<br>• Saved automatically with queue profiles and named presets. Click <strong>Apply to Waiting</strong> to update already-queued items.
        </div>
      </div>

      <div class="field-block">
        <span class="field-label">Saved Presets</span>
        <div class="inline-row">
          <select
            id="sel-named-preset" class="full-input" aria-label="Saved preset"
            value={selectedNamedPreset}
            onchange={(event) => {
              const chosenId = event.currentTarget.value;
              if (chosenId) setup?.choosePreset(chosenId);
            }}
          >
            <option value="">Load saved preset…</option>
            {#each setup?.presets ?? [] as preset (preset.id)}
              <option value={preset.id}>{preset.name}</option>
            {/each}
          </select>
          <button id="btn-save-named-preset" onclick={() => setup?.savePreset()} class="btn btn-ghost btn-sm" type="button">Save…</button>
          <button id="btn-delete-named-preset" class="btn btn-ghost btn-sm" class:hidden={!selectedNamedPreset} onclick={() => run(() => setup?.deletePreset(selectedNamedPreset))} type="button" title="Delete saved preset" aria-label="Delete saved preset">×</button>
        </div>
        {#if matchedPreset}
          <div class="muted" style="font-size:11px;color:var(--ok);margin-top:4px;">✓ Matches saved preset <strong>{matchedPreset.name}</strong></div>
        {/if}
      </div>
    </div>
  </div>

  <div class="setup-card">
    <span class="setup-kicker">Encoded File Location &amp; Storage</span>

    <div class="field-block">
      <span class="field-label">Where to Put Encoded Files</span>
      <div class="seg-grid-2" id="seg-output-mode" role="group" aria-label="Output Mode">
        <button type="button" data-out-mode="template_folder" onclick={() => setOutput("mode", "template_folder")} class="seg-btn" class:active={!replacing} aria-pressed={!replacing}>Save to Folder</button>
        <button type="button" data-out-mode="replace_original" onclick={() => setOutput("mode", "replace_original")} class="seg-btn" class:active={replacing} aria-pressed={replacing}>Replace Original</button>
      </div>
    </div>

    <div id="wrap-out-folder" class="sidebar-panel-stack" class:hidden={replacing}>
      <div class="setup-row-between">
        <div class="min-w-0" style="flex:1;">
          <div class="inline-row" style="gap:6px;">
            <span class="field-label">Base Folder</span>
            <button id="btn-reset-dest-root" onclick={() => update((patch) => { patch.destination_root = null; })} class="btn-link" class:hidden={!queue?.destination_root} type="button" style="font-size:10.5px;">Reset</button>
          </div>
          <div id="lbl-dest-root" class="truncate" style="font-size:12px;font-weight:500;">{queue?.destination_root || "Same folder as source"}</div>
        </div>
        <button id="btn-choose-dest" onclick={() => run(() => setup?.chooseDestination())} class="btn btn-secondary btn-sm" type="button">Change</button>
      </div>

      <div class="field-block">
        <div class="setup-row-between">
          <span class="field-label" style="display:inline-flex;align-items:center;">
            <label for="inp-out-template" style="cursor:pointer;">Path &amp; Name Template</label>
            <button type="button" class="help-q-btn" data-help-toggle="help-tmpl-box" aria-expanded={Boolean(help["help-tmpl-box"])} class:active={help["help-tmpl-box"]} onclick={() => help["help-tmpl-box"] = !help["help-tmpl-box"]} title="Available template variables">?</button>
          </span>
        </div>
        <input id="inp-out-template" onchange={(event) => setOutput("path_template", event.currentTarget.value.trim() || null)} type="text" value={output?.path_template ?? ""} class="full-input mono" style="font-size:11px;" placeholder="Default: &#36;&#123;stem&#125;.&#36;&#123;tag&#125;.&#36;&#123;ext&#125;" />
        <div class="out-preset-chips">
          <button type="button" class="out-chip-btn" onclick={(event) => setOutput("path_template", event.currentTarget.dataset.outTmpl || null)} data-out-tmpl="" class:active={!output?.path_template} title={'Default: $sourceFolder/${stem}.${tag}.${ext} (or $destRoot/$relDir/…)'}>Default</button>
          <button type="button" class="out-chip-btn" onclick={(event) => setOutput("path_template", event.currentTarget.dataset.outTmpl || null)} data-out-tmpl="$sourceFolder/encoded/$sourceFileName" class:active={output?.path_template === "$sourceFolder/encoded/$sourceFileName"} title="Put in encoded subfolder">$sourceFolder/encoded</button>
          <button type="button" class="out-chip-btn" onclick={(event) => setOutput("path_template", event.currentTarget.dataset.outTmpl || null)} data-out-tmpl="$sourceFilePath/..&#47;&#36;&#123;sourceFileNameStem&#125;.encoded.&#36;&#123;ext&#125;" class:active={output?.path_template === '$sourceFilePath/../${sourceFileNameStem}.encoded.${ext}'} title="Adjacent .encoded file">../*.encoded</button>
        </div>
        {#if !output?.path_template}
          {@const defaultTag = recipe?.family === "remux" ? "remux" : (recipe?.codec === "av1" ? "av1" : "hevc")}
          {@const defaultExt = recipe?.container === "mp4" ? "mp4" : "mkv"}
          {@const defaultDir = queue?.destination_root ? "$destRoot/$relDir" : "$sourceFolder"}
          <div class="muted mono truncate" style="font-size:10.5px;line-height:1.35;" title={`Default output: ${defaultDir}/video.${defaultTag}.${defaultExt}`}>
            Default → {defaultDir}/video.{defaultTag}.{defaultExt}
          </div>
        {/if}
        <div id="help-tmpl-box" class="help-tip-box" class:hidden={!help["help-tmpl-box"]}>
          <strong>Default:</strong> <code>$sourceFolder/&#36;&#123;stem&#125;.&#36;&#123;tag&#125;.&#36;&#123;ext&#125;</code> (or <code>$destRoot/$relDir/…</code> when Base Folder is set).<br>
          <strong>Variables (<code>$var</code> or <code>&#36;&#123;var&#125;</code>):</strong><br>
          <code>$sourceFolder</code> · <code>$sourceFilePath</code> · <code>$sourceFileName</code><br>
          <code>$sourceFileNameStem</code> · <code>$sourceExt</code> · <code>$ext</code> · <code>$tag</code> · <code>$codec</code> · <code>$crf</code> · <code>$destRoot</code> · <code>$relDir</code>
        </div>
      </div>

      <div class="field-block">
        <span class="field-label">Regex Rename on Filename Stem (Optional)</span>
        <div class="out-regex-row">
          <input id="inp-out-regex-find" onchange={(event) => { const value = event.currentTarget.value; void setOutput("regex_find", value.trim() ? value : null); }} type="text" value={output?.regex_find ?? ""} class="full-input mono" style="font-size:11px;" placeholder="Find regex (e.g. _RAW$)" />
          <input id="inp-out-regex-replace" onchange={(event) => setOutput("regex_replace", event.currentTarget.value || null)} type="text" value={output?.regex_replace ?? ""} class="full-input mono" style="font-size:11px;" placeholder="Replace ($1)" />
        </div>
      </div>
    </div>

    <div id="wrap-out-replace" class="sidebar-panel-stack" class:hidden={!replacing}>
      <div class="field-block">
        <label class="field-label" for="sel-replace-behavior">Original File Handling</label>
        <select id="sel-replace-behavior" onchange={(event) => { const value = event.currentTarget.value; if (value === "auto_delete_original" || value === "keep_for_comparison") void setOutput("replace_behavior", value); }} class="full-input" value={output?.replace_behavior ?? "auto_delete_original"}>
          <option value="keep_for_comparison">Compare before deleting original (safest)</option>
          <option value="auto_delete_original">Replace &amp; remove original after verify</option>
        </select>
      </div>
      <div class="muted" style="font-size:11px;line-height:1.4;">
        Uses fault-tolerant staged replacement: verifies new output first, backs up original before swap, and preserves staged output if anything fails.
      </div>
    </div>

    <div id="out-preflight-box" class="out-preflight-box">
      <div class="setup-row-between" style="gap:6px;">
        <span id="lbl-preflight-status" class="badge" style="font-size:10px;">Preflight ready</span>
        <div class="inline-row" style="gap:6px;">
          <button id="btn-preflight-preview" onclick={() => run(() => setup?.previewPaths())} class="btn-link" type="button" style="font-size:11px;">Preview paths…</button>
        </div>
      </div>
      <div id="lbl-out-preview-sample" class="mono muted truncate" style="font-size:10.5px;margin-top:4px;">—</div>
    </div>

    <div class="field-block">
      <div class="setup-row-between" style="font-size:11px;">
        <span class="muted">Free Space</span>
        <button id="btn-volume-reserve" onclick={() => setup?.configureReserve()} class="btn-link" type="button"><span id="lbl-dest-space">{space ? `${formatBytes(space.free_bytes)} free (${space.mount_point})` : "Auto"}</span></button>
      </div>
      <div class="disk-bar-track"><div id="disk-bar-fill" class="disk-bar-fill" style:width={`${diskPercent}%`}></div></div>
    </div>
  </div>

  <div class="setup-card">
    <div class="setup-card-head">
      <span class="setup-kicker">Originals &amp; Decide Later</span>
    </div>

    <div id="wrap-cleanup-policy" class="field-block" class:hidden={replacing}>
      <label class="field-label" for="sel-cleanup-policy">After Encoding Policy</label>
      <select id="sel-cleanup-policy" onchange={(event) => {
        const value = event.currentTarget.value;
        if (value === "keep_originals" || value === "review_after_completion" || value === "trash_after_each_file") {
          void update((patch) => { patch.cleanup_policy = value; });
        }
      }} class="full-input" value={queue?.cleanup_policy ?? "keep_originals"}>
        <option value="keep_originals">Keep originals (default)</option>
        <option value="review_after_completion">Keep &amp; prompt to review later</option>
        <option value="trash_after_each_file">Auto-delete / Trash after verify</option>
      </select>
      <div id="lbl-keep-original-sub" class="check-sub">{cleanupPolicyHint}</div>
    </div>

    <div class="sidebar-panel-stack" style="gap:6px;">
      <label class="check-row-card" style="cursor:pointer;">
        <div class="min-w-0">
          <div class="check-title">Minimum savings guardrail</div>
          <div class="check-sub">Keep original if &lt; <input id="inp-min-savings-pct" onchange={(event) => { const value = Math.max(0, Number(event.currentTarget.value) || 0); void update((patch) => { patch.min_savings_pct = value; }); }} type="number" min="0" max="95" step="1" value={queue?.min_savings_pct ?? 5} class="pct-inline-inp" />% or &lt; <input id="inp-min-savings-mb" onchange={(event) => { const value = Math.max(0, Number(event.currentTarget.value) || 0); void update((patch) => { patch.min_savings_mb = value; }); }} type="number" min="0" max="50000" step="1" value={queue?.min_savings_mb ?? 0} class="pct-inline-inp" style="width:48px;" /> MB</div>
        </div>
        <input type="checkbox" id="chk-min-savings" onchange={(event) => { const value = event.currentTarget.checked; void update((patch) => { patch.min_savings_enabled = value; }); }} class="switch-chk" checked={queue?.min_savings_enabled} />
      </label>
      <div class="out-preset-chips">
        <button type="button" class="out-chip-btn" data-savings-preset="5:50" onclick={() => useSavingsPreset(50)} class:active={queue?.min_savings_enabled && queue.min_savings_pct === 5 && queue.min_savings_mb === 50} title="Require at least 5% AND 50 MB saved">Preset: 5% &amp; 50 MB</button>
        <button type="button" class="out-chip-btn" data-savings-preset="5:5" onclick={() => useSavingsPreset(5)} class:active={queue?.min_savings_enabled && queue.min_savings_pct === 5 && queue.min_savings_mb === 5} title="Require at least 5% AND 5 MB saved">Preset: 5% &amp; 5 MB</button>
      </div>
      <label class="check-row-card" style="cursor:pointer;margin-top:4px;">
        <div class="min-w-0">
          <div class="check-title">Early abort low-savings encode</div>
          <div class="check-sub">At <input id="inp-early-abort-check" onchange={(event) => { const v = Math.max(1, Math.min(90, Math.round(Number(event.currentTarget.value) || 10))); void setOutput("early_abort_check_pct", v); }} type="number" min="1" max="90" step="1" value={output?.early_abort_check_pct ?? 10} class="pct-inline-inp" />% done, cancel &amp; skip if est. &lt; <input id="inp-early-abort-min" onchange={(event) => { const v = Math.max(0, Math.min(95, Math.round(Number(event.currentTarget.value) || 0))); void setOutput("early_abort_min_savings_pct", v); }} type="number" min="0" max="95" step="1" value={output?.early_abort_min_savings_pct ?? 10} class="pct-inline-inp" />% smaller</div>
        </div>
        <input type="checkbox" id="chk-early-abort" onchange={(event) => { void setOutput("early_abort_enabled", event.currentTarget.checked); }} class="switch-chk" checked={Boolean(output?.early_abort_enabled)} />
      </label>
    </div>

    <div class="inline-row" style="gap:6px;flex-wrap:wrap;margin-top:2px;">
      <button type="button" id="btn-side-review-originals" onclick={() => run(() => setup?.reviewOriginals())} class="btn btn-sm btn-secondary" style="flex:1;" disabled={!setup?.completedCount} title={!setup?.completedCount ? 'Complete at least one encode to manage original and encoded output files' : 'Manage original files and encoded outputs'}>{`Manage Files (${setup?.keptCompletedCount || setup?.completedCount || 0})…`}</button>
      <button type="button" id="btn-side-resolve-staged" onclick={() => setup?.compareStaged()} class="btn btn-sm btn-primary" class:hidden={!setup?.stagedCount} style="flex:1;">{`Compare Staged (${setup?.stagedCount ?? 0})…`}</button>
    </div>
  </div>

  <div class="setup-card" style="padding:0;overflow:hidden;">
    <button id="btn-toggle-advanced" class="accordion-btn" type="button" aria-expanded={advanced} onclick={() => advanced = !advanced}>
      <div>
        <div class="check-title">Overnight &amp; System Rules</div>
        <div id="lbl-advanced-summary" class="check-sub">{advancedSummary}</div>
      </div>
      <svg class="acc-chev" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" viewBox="0 0 24 24"><path stroke-linecap="round" stroke-linejoin="round" d="m19.5 8.25-7.5 7.5-7.5-7.5"/></svg>
    </button>
    <div id="advanced-drawer" class="accordion-body" class:hidden={!advanced}>
      <div class="field-block">
        <label class="field-label" for="sel-parallel-encode-limit">Parallel Queue Items</label>
        <select id="sel-parallel-encode-limit" onchange={(event) => { const n = Math.max(1, Math.min(8, Number(event.currentTarget.value) || 1)); void run(() => setup?.setParallelLimit(n)); }} class="full-input" value={String(setup?.parallelEncodeLimit ?? 1)}>
          {#each [1, 2, 3, 4, 5, 6, 7, 8] as count (count)}
            <option value={String(count)}>{count === 1 ? "1 (Sequential, default)" : `${count} parallel encodes`}</option>
          {/each}
        </select>
      </div>
      <div class="field-block">
        <span class="field-label">CPU Priority (applies live &amp; next files)</span>
        <select id="sel-priority" onchange={(event) => { const value = event.currentTarget.value; if (value === "background" || value === "below_normal" || value === "normal") void update((patch) => { patch.priority = value; }); }} class="full-input" value={queue?.priority ?? "background"}>
          <option value="background">Background (Low, default)</option>
          <option value="below_normal">Quiet / Below Normal</option>
          <option value="normal">Normal (Full Speed)</option>
        </select>
      </div>
      <div class="field-block">
        <label class="field-label" for="sel-error-policy">Error Policy</label>
        <select id="sel-error-policy" onchange={(event) => { const value = event.currentTarget.value; if (value === "continue" || value === "pause_on_first") void update((patch) => { patch.error_policy = value; }); }} class="full-input" value={queue?.error_policy ?? "continue"}>
          <option value="continue">Continue on individual errors</option>
          <option value="pause_on_first">Pause on first error</option>
        </select>
      </div>
      <label class="check-row-card" style="cursor:pointer;"><span class="check-title">Include nested subfolders</span><input type="checkbox" id="chk-recursive" onchange={(event) => { const value = event.currentTarget.checked; void update((patch) => { patch.recursive_import = value; }); }} class="switch-chk" checked={queue?.recursive_import ?? true} /></label>
      <label class="check-row-card" style="cursor:pointer;"><span class="check-title">Keep computer awake</span><input type="checkbox" id="chk-keep-awake" onchange={(event) => { const value = event.currentTarget.checked; void update((patch) => { patch.keep_awake = value; }); }} class="switch-chk" checked={queue?.keep_awake ?? true} /></label>
      <label class="check-row-card" style="cursor:pointer;"><span class="check-title">Full A/V decode verify</span><input type="checkbox" id="chk-full-decode" onchange={(event) => { const value = event.currentTarget.checked; void update((patch) => { patch.full_decode_verify = value; }); }} class="switch-chk" checked={queue?.full_decode_verify} /></label>
    </div>
  </div>
</div>
