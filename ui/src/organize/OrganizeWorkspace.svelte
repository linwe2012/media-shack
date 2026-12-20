<script lang="ts">
  import ReviewPages from "../components/ReviewPages.svelte";
  import SegmentedControl from "../components/SegmentedControl.svelte";
  import {
    organizeState,
    type OrganizePagerView,
    type OrganizeSentinelView,
    type OrganizeLargestEntry,
    type OrganizeFaceClusterView,
  } from "./organize-state.svelte";
  import SwitchRow from "../components/SwitchRow.svelte";
  import { showToast } from "../chrome/chrome.svelte";

  interface SimilarioSettings {
    cropdetect: boolean;
    use_audio: boolean;
    duration_tolerance_pct: number;
    window_count: number;
    skip_secs: number;
  }

  const DEFAULT_SIMILARIO: SimilarioSettings = {
    cropdetect: true,
    use_audio: false,
    duration_tolerance_pct: 20,
    window_count: 5,
    skip_secs: 15,
  };

  let clearingCache = $state(false);
  let batchTagText = $state("");
  let batchTagBusy = $state(false);
  let busySuggestionKeys = $state<Record<string, boolean>>({});
  let busyWmTagKeys = $state<Record<string, boolean>>({});
  let faceNameDrafts = $state<Record<string, string>>({});
  let faceLabelBusy = $state<Record<string, boolean>>({});
  let faceCropUrls = $state<Record<string, string>>({});

  // T3: Similario perceptual similarity settings
  let similario = $state<SimilarioSettings>({ ...DEFAULT_SIMILARIO });
  let similarioLoaded = $state(false);
  let similarioSaving = $state(false);

  // T3: Custom visual tag vocabulary
  let customVocab = $state<string[]>([]);
  let customVocabLoaded = $state(false);
  let customVocabDraft = $state("");
  let customVocabSaving = $state(false);

  $effect(() => {
    if (organizeState.activeSubtab === "duplicates" && !similarioLoaded) {
      similarioLoaded = true;
      void window.__TAURI__.core
        .invoke<SimilarioSettings>("get_similario_settings")
        .then((s) => {
          similario = s;
        })
        .catch(() => {
          similarioLoaded = false;
        });
    }
  });

  $effect(() => {
    if (organizeState.activeSubtab === "watermarks" && !customVocabLoaded) {
      customVocabLoaded = true;
      void window.__TAURI__.core
        .invoke<string[]>("get_visual_tag_custom_vocab")
        .then((tags) => {
          customVocab = tags;
        })
        .catch(() => {
          customVocabLoaded = false;
        });
    }
  });

  async function saveSimilarioSettings(next: SimilarioSettings = similario) {
    if (similarioSaving) return;
    similarioSaving = true;
    try {
      const saved = await window.__TAURI__.core.invoke<SimilarioSettings>("set_similario_settings", {
        settings: {
          cropdetect: Boolean(next.cropdetect),
          use_audio: Boolean(next.use_audio),
          duration_tolerance_pct: Number(next.duration_tolerance_pct) || 20,
          window_count: Math.round(Number(next.window_count) || 5),
          skip_secs: Number(next.skip_secs) || 0,
        },
      });
      similario = saved;
    } catch (err) {
      showToast(`Failed to save similarity settings: ${String(err)}`, "warn");
    } finally {
      similarioSaving = false;
    }
  }

  async function persistCustomVocab(nextTags: string[]) {
    if (customVocabSaving) return;
    customVocabSaving = true;
    try {
      const saved = await window.__TAURI__.core.invoke<string[]>("set_visual_tag_custom_vocab", {
        tags: nextTags,
      });
      customVocab = saved;
    } catch (err) {
      showToast(`Failed to update custom tag vocabulary: ${String(err)}`, "warn");
    } finally {
      customVocabSaving = false;
    }
  }

  async function handleAddCustomVocab() {
    const incoming = customVocabDraft
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);
    if (!incoming.length) return;
    const merged = [...customVocab];
    const seen = new Set(merged.map((t) => t.toLowerCase()));
    for (const tag of incoming) {
      if (!seen.has(tag.toLowerCase())) {
        seen.add(tag.toLowerCase());
        merged.push(tag);
      }
    }
    await persistCustomVocab(merged);
    customVocabDraft = "";
  }

  async function handleRemoveCustomVocab(tag: string) {
    const next = customVocab.filter((t) => t !== tag);
    await persistCustomVocab(next);
  }

  let lastCheckShift = false;

  function loadMoreObserver(node: HTMLElement, onTrigger: () => Promise<void> | void) {
    let busy = false;
    const root = document.querySelector<HTMLElement>(".ws-main") ?? null;
    const obs = new IntersectionObserver(
      (entries) => {
        if (busy) return;
        if (entries.some((e) => e.isIntersecting)) {
          busy = true;
          Promise.resolve(onTrigger()).finally(() => {
            busy = false;
          });
        }
      },
      { root, rootMargin: "320px 0px" }
    );
    obs.observe(node);
    return {
      update(nextFn: () => Promise<void> | void) {
        onTrigger = nextFn;
      },
      destroy() {
        obs.disconnect();
      },
    };
  }

  $effect(() => {
    const f = organizeState.faces;
    if (!f) return;
    for (const grp of f.clusters) {
      if (grp.cropPath && !faceCropUrls[grp.cropPath]) {
        const cp = grp.cropPath;
        f.loadCropUrl(cp)
          .then((url) => {
            faceCropUrls = { ...faceCropUrls, [cp]: url };
          })
          .catch(() => {});
      }
      if (faceNameDrafts[grp.groupId] === undefined) {
        faceNameDrafts[grp.groupId] = grp.label || "";
      }
    }
  });

  function getOrderedLargestIds(): string[] {
    const l = organizeState.largest;
    if (!l) return [];
    const out: string[] = [];
    for (const r of l.rows) {
      if (r.kind === "item") out.push(r.id);
    }
    return out;
  }

  function getOrderedDedupeIds(): string[] {
    const d = organizeState.duplicates;
    if (!d) return [];
    const out: string[] = [];
    for (const g of d.groups) {
      for (const it of g.items) out.push(it.jobId);
    }
    return out;
  }

  function getOrderedWatermarkIds(): string[] {
    const w = organizeState.watermarks;
    if (!w) return [];
    return w.files.map((f) => f.id);
  }

  async function handleClearCache() {
    const d = organizeState.duplicates;
    if (!d || clearingCache || d.cacheEntryCount === 0) return;
    clearingCache = true;
    try {
      await d.onClearCache();
    } finally {
      clearingCache = false;
    }
  }

  async function handleBatchTag() {
    const w = organizeState.watermarks;
    if (!w || batchTagBusy) return;
    batchTagBusy = true;
    try {
      await w.onBatchTag(batchTagText.trim());
    } finally {
      batchTagBusy = false;
    }
  }

  async function handleAcceptSug(jobId: string, assetId: string, tagName: string) {
    const w = organizeState.watermarks;
    const key = `${assetId}::${tagName}`;
    if (!w || busySuggestionKeys[key]) return;
    busySuggestionKeys = { ...busySuggestionKeys, [key]: true };
    try {
      await w.onAcceptSuggestion(jobId, assetId, tagName);
    } finally {
      const next = { ...busySuggestionKeys };
      delete next[key];
      busySuggestionKeys = next;
    }
  }

  async function handleDismissSug(assetId: string, tagName: string) {
    const w = organizeState.watermarks;
    const key = `${assetId}::${tagName}`;
    if (!w || busySuggestionKeys[key]) return;
    busySuggestionKeys = { ...busySuggestionKeys, [key]: true };
    try {
      await w.onDismissSuggestion(assetId, tagName);
    } finally {
      const next = { ...busySuggestionKeys };
      delete next[key];
      busySuggestionKeys = next;
    }
  }

  async function handleApplyWmTag(jobId: string, tag: string) {
    const w = organizeState.watermarks;
    const key = `${jobId}::${tag}`;
    if (!w || busyWmTagKeys[key]) return;
    busyWmTagKeys = { ...busyWmTagKeys, [key]: true };
    try {
      await w.onApplyWatermarkTag(jobId, tag);
    } finally {
      const next = { ...busyWmTagKeys };
      delete next[key];
      busyWmTagKeys = next;
    }
  }

  async function handleLabelFace(grp: OrganizeFaceClusterView) {
    const f = organizeState.faces;
    if (!f || faceLabelBusy[grp.groupId]) return;
    const val = (faceNameDrafts[grp.groupId] ?? grp.label ?? "").trim();
    faceLabelBusy = { ...faceLabelBusy, [grp.groupId]: true };
    try {
      await f.onLabelFace(grp.groupId, val);
    } finally {
      const next = { ...faceLabelBusy };
      delete next[grp.groupId];
      faceLabelBusy = next;
    }
  }
</script>

{#snippet pagerBar(p: OrganizePagerView)}
  <div class="inline-row" style="justify-content:space-between;padding:6px 10px;border-radius:9px;background:var(--surface);border:1px solid var(--border);font-size:11.5px;">
    <span class="muted tabular-nums">Showing {p.startLabel}–{p.endLabel} of {p.totalLabel} {p.unit} (Page {p.curPage + 1} / {p.totalPages})</span>
    <div class="inline-row" style="gap:6px;">
      <button type="button" class="btn btn-sm btn-secondary" disabled={p.curPage === 0} onclick={() => p.onGoPage(0)}>First</button>
      <button type="button" class="btn btn-sm btn-secondary" disabled={p.curPage === 0} onclick={() => p.onGoPage(p.curPage - 1)}>Prev</button>
      <button type="button" class="btn btn-sm btn-secondary" disabled={p.curPage >= p.totalPages - 1} onclick={() => p.onGoPage(p.curPage + 1)}>Next</button>
      <button type="button" class="btn btn-sm btn-secondary" disabled={p.curPage >= p.totalPages - 1} onclick={() => p.onGoPage(p.totalPages - 1)}>Last</button>
    </div>
  </div>
{/snippet}

{#snippet loadMoreBar(s: OrganizeSentinelView)}
  <div
    id="org-load-more-sentinel"
    class="inline-row"
    style="justify-content:space-between;padding:8px 12px;border-radius:9px;background:var(--surface);border:1px solid var(--border);font-size:12px;"
    use:loadMoreObserver={s.onLoadMore}
  >
    <span class="muted tabular-nums">
      Showing <strong>{s.loadedLabel}</strong> of <strong>{s.totalLabel}</strong> {s.unit} ·
      <span id="org-bg-meta">{organizeState.bgMetaText ?? s.bgMetaText}</span>
    </span>
    <button type="button" id="org-load-more-btn" class="btn btn-sm btn-secondary" disabled={s.loading} onclick={() => s.onLoadMore()}>
      {s.loading ? "Loading…" : `Show +${s.nextStep} more`}
    </button>
  </div>
{/snippet}

{#snippet tagChipRow(
  jobId: string,
  tags: string[],
  inline: boolean,
  onUntag: (jobId: string, tag: string) => Promise<void> | void,
  onAddTag: (jobId: string) => void
)}
  <div class={inline ? "org-largest-tags" : "inline-row"} style={inline ? "" : "gap:4px;flex-wrap:wrap;margin-top:4px;"}>
    {#each tags as t (t)}
      <span class="tag-chip">
        {t}
        <button
          type="button"
          class="tag-chip-x"
          title="Remove tag"
          onclick={(ev) => {
            ev.stopPropagation();
            onUntag(jobId, t);
          }}
        >×</button>
      </span>
    {/each}
    <button
      type="button"
      class="btn-link"
      style="font-size:11px;white-space:nowrap;"
      onclick={(ev) => {
        ev.stopPropagation();
        onAddTag(jobId);
      }}
    >+ Tag</button>
  </div>
{/snippet}

{#snippet largestRow(entry: OrganizeLargestEntry)}
  {#if entry.kind === "placeholder"}
    <article class="org-largest-row is-placeholder" aria-hidden="true">
      <div class="org-largest-inner">
        <span class="ms-skel-box"></span>
        <div class="org-largest-meta">
          <div class="org-largest-line1" style="gap:8px;">
            <span class="muted tabular-nums" style="font-size:11px;font-weight:700;min-width:44px;">#{entry.rank.toLocaleString()}</span>
            <span class="ms-skel-bar" style="width:46%;height:12px;"></span>
            <span class="ms-skel-bar" style="width:44px;height:14px;"></span>
          </div>
          <span class="ms-skel-bar" style="width:68%;height:10px;margin-top:4px;"></span>
        </div>
        <div class="org-largest-right">
          <div class="org-largest-stats" style="display:flex;flex-direction:column;align-items:flex-end;gap:4px;">
            <span class="ms-skel-bar" style="width:58px;height:12px;"></span>
            <span class="ms-skel-bar" style="width:72px;height:10px;"></span>
          </div>
          <span class="ms-skel-bar" style="width:56px;height:24px;border-radius:6px;"></span>
        </div>
      </div>
    </article>
  {:else if organizeState.largest}
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
    <article
      class="org-largest-row"
      class:selected={entry.selected}
      data-org-job-card={entry.id}
      onclick={(ev) => {
        if ((ev.target as HTMLElement | null)?.closest("button, input")) return;
        organizeState.largest?.onSelectCard(entry.id, ev.shiftKey, getOrderedLargestIds());
      }}
    >
      <div class="org-size-fill" class:org-size-share={organizeState.largest.sizeScale === "share_of_total"}
        style:width={entry.pct + "%"} aria-hidden="true"></div>
      <div class="org-largest-inner">
        <input
          type="checkbox"
          class="org-del-chk"
          checked={entry.checked}
          disabled={entry.protected}
          onclick={(ev) => {
            lastCheckShift = ev.shiftKey;
          }}
          onchange={(ev) => {
            const shift = lastCheckShift;
            lastCheckShift = false;
            organizeState.largest?.onToggleCheck(
              entry.id,
              (ev.currentTarget as HTMLInputElement).checked,
              shift,
              getOrderedLargestIds()
            );
          }}
        />
        <span class="muted tabular-nums org-largest-rank">#{entry.rank.toLocaleString()}</span>
        <div class="org-largest-meta">
          <div class="org-largest-line1">
            <div class="org-largest-title-group">
              <strong style="font-size:13px;" class="truncate">{entry.name}</strong>
              {#if entry.protected}
                <span class="badge badge-warn" style="flex-shrink:0;">Protected ★</span>
              {/if}
              {@render tagChipRow(entry.id, entry.tags, true, organizeState.largest.onUntag, organizeState.largest.onAddTag)}
            </div>
            <span class="badge org-largest-format-badge">{entry.formatBadge}</span>
          </div>
          <div class="org-largest-line2">
            <div class="mono muted truncate" style="font-size:11px;flex:1;min-width:0;" title={entry.sourcePath}>{entry.sourcePath}</div>
            {#if entry.subLine}
              <div class="muted tabular-nums" style="font-size:11px;flex-shrink:0;">{entry.subLine}</div>
            {/if}
          </div>
        </div>
        <div class="org-largest-right">
          <div class="org-largest-size tabular-nums">{entry.sizeLabel}</div>
          {#if entry.share}
            <div class="tabular-nums muted" style="font-size:11px" title="Share of total size of these results">{entry.share}</div>
          {/if}
        </div>
      </div>
    </article>
  {/if}
{/snippet}

<div id="org-tab-pane" class:hidden={organizeState.tabPaneHidden}>
  {#if organizeState.empty}
    <div class="queue-empty-box">
      <strong>No files attached to "{organizeState.empty.queueName}" yet</strong>
      <p class="muted" style="font-size:12px;margin:6px 0 12px;">
        Attach videos or a folder to analyze largest files, duplicates, watermarks, faces, and tag sorting in this tab — or browse global tools on the left.
      </p>
      <div class="inline-row" style="gap:8px;justify-content:center;flex-wrap:wrap;">
        <button type="button" id="org-empty-folder" class="btn btn-primary btn-sm" onclick={organizeState.empty.onAddFolder}>+ Add Folder</button>
        <button type="button" id="org-empty-files" class="btn btn-secondary btn-sm" onclick={organizeState.empty.onAddFiles}>+ Add Files</button>
      </div>
    </div>
  {:else if organizeState.activeSubtab === "largest" && organizeState.largest}
    {@const l = organizeState.largest}
    <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
      <span class="muted" style="font-size:12px;">Size bars</span>
      <SegmentedControl ariaLabel="Size bars" options={[
        { value: "relative_to_largest", label: "Relative to largest" },
        { value: "share_of_total", label: "Share of total size" },
      ]} value={l.sizeScale} onchange={l.onScale} size="sm" />
    </div>
    {#if l.selectedCount > 0}
      <div class="org-largest-sel-bar">
        <strong class="tabular-nums" style="font-size:12.5px;">{l.selectedCount.toLocaleString()} selected · {l.selectedBytesLabel}</strong>
        <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
          <button type="button" id="org-fwd-largest" class="btn btn-sm btn-primary" onclick={l.onForwardSelected}>Forward Selected to Transcode</button>
          <button type="button" id="org-trash-selected" class="btn btn-sm btn-danger" onclick={l.onTrashSelected}>Delete Selected…</button>
        </div>
      </div>
    {/if}
    {#if l.pager}
      {@render pagerBar(l.pager)}
    {/if}
    {#if l.virtual}
      <div id="org-largest-virtual" class="org-largest-list">
        <div id="org-largest-vtop" style="height:{l.vTopPx}px;"></div>
        <div id="org-largest-vitems" class="org-largest-list-items">
          {#each l.rows as entry (entry.kind === "item" ? entry.id : `ph-${entry.rank}`)}
            {@render largestRow(entry)}
          {/each}
        </div>
        <div id="org-largest-vbottom" style="height:{l.vBottomPx}px;"></div>
      </div>
    {:else}
      <div class="org-largest-list">
        {#each l.rows as entry (entry.kind === "item" ? entry.id : `ph-${entry.rank}`)}
          {@render largestRow(entry)}
        {/each}
      </div>
    {/if}
    {#if l.pager}
      {@render pagerBar(l.pager)}
    {/if}
    {#if l.sentinel}
      {@render loadMoreBar(l.sentinel)}
    {/if}
  {:else if organizeState.activeSubtab === "duplicates" && organizeState.duplicates}
    {@const d = organizeState.duplicates}
    {@const prog = organizeState.dedupeProgress}
    <div class="org-cache-bar">
      <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
        <strong>SQLite Hash Cache:</strong>
        <span class="tabular-nums">{d.cacheSummaryLabel}</span>
      </div>
      <div class="inline-row" style="gap:8px;">
        <button
          type="button"
          id="org-clear-cache"
          class="btn btn-sm btn-secondary"
          disabled={clearingCache || d.cacheEntryCount === 0}
          title={d.cacheEntryCount === 0 ? "Hash cache is already empty" : ""}
          onclick={handleClearCache}
        >{clearingCache ? "Deleting…" : "Delete Hash Cache"}</button>
      </div>
    </div>
    <details class="setup-card" id="org-similario-card">
      <summary class="setup-row-between" style="cursor: default;list-style:none;">
        <span class="setup-kicker" style="margin:0;">Perceptual Similarity Tuning (Similario)</span>
        <span class="muted tabular-nums" style="font-size:11px;">
          {similario.cropdetect ? "Cropdetect" : "Full frame"} · {similario.use_audio ? "Video+Audio" : "Video only"} · ±{similario.duration_tolerance_pct}% dur · {similario.window_count} windows
        </span>
      </summary>
      <div class="sidebar-panel-stack" style="gap:8px;margin-top:10px;">
        <SwitchRow
          id="org-sim-cropdetect"
          variant="row"
          title="Auto-crop black bars (cropdetect)"
          subtitle="Ignores letterbox/pillarbox borders when matching perceptual frames."
          checked={similario.cropdetect}
          disabled={similarioSaving}
          onchange={(checked) => { similario.cropdetect = checked; }}
        />
        <SwitchRow
          id="org-sim-audio"
          variant="row"
          title="Use audio fingerprint"
          subtitle="Combines audio similarity with visual frame hashes when audio tracks exist."
          checked={similario.use_audio}
          disabled={similarioSaving}
          onchange={(checked) => { similario.use_audio = checked; }}
        />
        <div class="inline-row" style="gap:10px;flex-wrap:wrap;">
          <label class="field-block" style="flex:1;min-width:130px;">
            <span class="field-label">Duration tolerance (%)</span>
            <input
              id="org-sim-dur-tol"
              class="full-input tabular-nums"
              type="number"
              min="5"
              max="100"
              step="1"
              bind:value={similario.duration_tolerance_pct}
            />
          </label>
          <label class="field-block" style="flex:1;min-width:110px;">
            <span class="field-label">Sample windows (3–10)</span>
            <input
              id="org-sim-windows"
              class="full-input tabular-nums"
              type="number"
              min="3"
              max="10"
              step="1"
              bind:value={similario.window_count}
            />
          </label>
          <label class="field-block" style="flex:1;min-width:120px;">
            <span class="field-label">Intro/outro skip (sec)</span>
            <input
              id="org-sim-skip"
              class="full-input tabular-nums"
              type="number"
              min="0"
              max="60"
              step="1"
              bind:value={similario.skip_secs}
            />
          </label>
        </div>
        <div class="inline-row" style="gap:8px;justify-content:flex-end;">
          <button
            type="button"
            class="btn btn-sm btn-secondary"
            disabled={similarioSaving}
            onclick={() => saveSimilarioSettings({ ...DEFAULT_SIMILARIO })}
          >Reset Defaults</button>
          <button
            type="button"
            id="org-sim-save"
            class="btn btn-sm btn-primary"
            disabled={similarioSaving}
            onclick={() => saveSimilarioSettings()}
          >{similarioSaving ? "Saving…" : "Save Tuning"}</button>
        </div>
      </div>
    </details>
    <div class="summary-hero-card">
      <div>
        <strong style="font-size:14px;">{d.totalGroupsCount.toLocaleString()} Exact / Similar Group{d.totalGroupsCount === 1 ? "" : "s"}</strong>
        <div class="muted" style="font-size:12px;margin-top:3px;">Uses cached BLAKE3/SHA-256 + perceptual frame/image hashes in SQLite. Exact copies can be bulk-selected safely; visually similar clips require manual review before Trashing.</div>
      </div>
      <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
        {#if d.totalGroupsCount === 0}
          <button
            type="button"
            id="btn-tab-dedupe-scan"
            class="btn btn-sm btn-primary"
            disabled={d.scanning || d.totalTabCount < 2}
            title={d.totalTabCount < 2 ? "Attach at least 2 files to scan for duplicates" : ""}
            onclick={d.onScan}
          >{d.scanning ? `Scanning (${Math.round(prog?.pct ?? d.scanPct)}%)…` : "Scan Duplicates & Similar"}</button>
        {/if}
        {#if d.recommendedCount > 0}
          <button type="button" id="org-select-redundant" class="btn btn-sm btn-secondary" onclick={d.onSelectRecommended}>
            Select Recommended ({d.recommendedCount.toLocaleString()})
          </button>
        {/if}
        {#if d.selectedCount > 0}
          <button type="button" id="org-trash-selected" class="btn btn-sm btn-danger" onclick={d.onTrashSelected}>
            Review Trash ({d.selectedCount.toLocaleString()} · {d.selectedBytesLabel})
          </button>
        {/if}
      </div>
    </div>
    {#if d.scanning}
      <div id="org-dedupe-progress" class="setup-card" style="padding:10px 14px;">
        <div class="inline-row" style="justify-content:space-between;font-size:12px;">
          <strong id="org-dedupe-prog-title">{prog?.title || "Scanning files…"}</strong>
          <span id="org-dedupe-prog-pct" class="muted tabular-nums">{Math.round(prog?.pct ?? d.scanPct)}%</span>
        </div>
        <div style="height:5px;border-radius:999px;background:var(--surface-2);overflow:hidden;margin:6px 0;">
          <div id="org-dedupe-prog-fill" style="height:100%;width:{Math.max(2, Math.min(100, Math.round(prog?.pct ?? d.scanPct)))}%;background:var(--accent-solid);transition:width .15s ease;"></div>
        </div>
        <div id="org-dedupe-prog-file" class="mono muted truncate" style="font-size:11px;">{prog?.currentFile || "Preparing…"}</div>
      </div>
    {/if}
    {#if d.totalGroupsCount === 0}
      <div class="setup-card" style="padding:24px;text-align:center;">
        <strong style="font-size:13px;">{d.totalTabCount < 2 ? "Attach at least 2 videos or images to find duplicates" : "No exact or similar duplicates computed yet (or every file is unique)"}</strong>
        <p class="muted" style="font-size:12px;margin:4px 0 0;">Click <strong>Scan Duplicates &amp; Similar</strong> above. File hashes are stored in SQLite so future scans skip re-hashing unchanged files.</p>
      </div>
    {:else}
      {#if d.pager}
        {@render pagerBar(d.pager)}
      {/if}
      <div class="sidebar-panel-stack">
        {#each d.groups as g (g.id)}
          <section class="dedupe-group-box">
            <div class="dedupe-group-head">
              <strong>{g.matchType}</strong>
              <span class="muted tabular-nums">{g.countLabel}</span>
            </div>
            <div>
              {#each g.items as it (it.jobId)}
                <div class="dedupe-member-row" class:trashed={it.trashed}>
                  <div class="inline-row min-w-0" style="gap:10px;flex:1;">
                    <input
                      type="checkbox"
                      class="org-del-chk"
                      checked={it.checked}
                      disabled={it.trashed || it.protected}
                      onclick={(ev) => {
                        lastCheckShift = ev.shiftKey;
                      }}
                      onchange={(ev) => {
                        const shift = lastCheckShift;
                        lastCheckShift = false;
                        d.onToggleCheck(
                          it.jobId,
                          (ev.currentTarget as HTMLInputElement).checked,
                          shift,
                          getOrderedDedupeIds()
                        );
                      }}
                    />
                    <div class="min-w-0" style="flex:1;">
                      <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
                        <strong style="font-size:12.5px;">{it.name}</strong>
                        <span class="badge {it.roleCls}">{it.roleLabel}</span>
                        {#if it.protected}
                          <span class="badge badge-warn">Protected ★</span>
                        {/if}
                      </div>
                      <div class="mono muted truncate" style="font-size:11px;margin-top:2px;">{it.relPath}</div>
                    </div>
                  </div>
                  <div class="inline-row tabular-nums" style="gap:8px;">
                    <div style="text-align:right;">
                      <div style="font-size:12px;font-weight:600;">{it.sizeLabel}</div>
                      <div class="muted" style="font-size:10.5px;">{it.resolution} · {it.bitrateMbps} Mbps</div>
                    </div>
                  </div>
                </div>
              {/each}
            </div>
          </section>
        {/each}
      </div>
      {#if d.pager}
        {@render pagerBar(d.pager)}
      {/if}
      {#if d.sentinel}
        {@render loadMoreBar(d.sentinel)}
      {/if}
    {/if}
  {:else if organizeState.activeSubtab === "watermarks" && organizeState.watermarks}
    {@const w = organizeState.watermarks}
    {@const te = organizeState.tagExtractProgress}
    <div class="summary-hero-card">
      <div>
        <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
          <strong style="font-size:14px;">Watermark Extraction &amp; Tagging</strong>
          {#if w.ocrEngineLabel}
            <span class="badge" class:badge-ok={w.ocrAiActive}>{w.ocrEngineLabel}</span>
          {/if}
          {#if w.visionEngineLabel}
            <span class="badge" class:badge-ok={w.visionAiActive}>{w.visionEngineLabel}</span>
          {/if}
        </div>
        <div class="muted" style="font-size:12px;margin-top:3px;">Scans watermarks &amp; learns from tags you assign to suggest matching tags for visually similar, co-tagged, or related videos.</div>
      </div>
      <div class="inline-row" style="gap:8px;flex-wrap:wrap;">
        {#if w.showOcrDownload}
          <button type="button" id="org-ocr-download" class="btn btn-sm btn-secondary" disabled={w.ocrDownloading} onclick={w.onOcrDownload}>
            {w.ocrDownloading ? "Downloading AI OCR…" : "Download AI OCR Models"}
          </button>
        {/if}
        <button type="button" id="org-suggest-tags" class="btn btn-sm btn-secondary" disabled={w.tagSuggesting || w.totalTabCount === 0} onclick={w.onSuggestTags}>
          {w.tagSuggesting ? "Suggesting Tags…" : "Suggest Tags"}
        </button>
        {#if w.tagSuggesting}
          <span class="muted tabular-nums" role="status">{w.tagProgress}</span>
          <button type="button" id="org-tag-stop" class="btn btn-sm btn-ghost" disabled={w.tagStopping} onclick={w.onStopSuggestions}>
            {w.tagStopping ? "Stopping…" : "Stop"}
          </button>
        {/if}
        <button type="button" id="org-ocr-scan" class="btn btn-sm btn-primary" disabled={w.scanning || w.totalTabCount === 0} onclick={w.onOcrScan}>
          {w.scanning ? "Extracting Watermarks…" : "Extract Watermarks"}
        </button>
      </div>
    </div>

    <details class="setup-card" id="org-custom-vocab-card">
      <summary class="setup-row-between" style="cursor: default;list-style:none;">
        <span class="setup-kicker" style="margin:0;">Custom Visual Tag Vocabulary</span>
        <span class="muted tabular-nums" style="font-size:11px;">{customVocab.length} custom tag{customVocab.length === 1 ? "" : "s"}</span>
      </summary>
      <div class="sidebar-panel-stack" style="gap:8px;margin-top:8px;">
        <div class="muted" style="font-size:11.5px;">Extra labels scored by local CLIP/SigLIP visual tagging alongside the built-in vocabulary.</div>
        <div class="inline-row" style="gap:6px;">
          <input
            type="text"
            id="org-custom-vocab-input"
            class="full-input"
            placeholder="Add custom tags (comma-separated, e.g. drone shot, timelapse, wedding)…"
            bind:value={customVocabDraft}
            onkeydown={(ev) => {
              if (ev.key === "Enter") {
                ev.preventDefault();
                void handleAddCustomVocab();
              }
            }}
          />
          <button
            type="button"
            id="org-custom-vocab-add"
            class="btn btn-sm btn-secondary"
            disabled={customVocabSaving || !customVocabDraft.trim()}
            onclick={() => handleAddCustomVocab()}
          >{customVocabSaving ? "Saving…" : "Add"}</button>
          {#if customVocab.length > 0}
            <button
              type="button"
              id="org-custom-vocab-clear"
              class="btn btn-sm btn-ghost"
              disabled={customVocabSaving}
              onclick={() => persistCustomVocab([])}
            >Clear</button>
          {/if}
        </div>
        {#if customVocab.length > 0}
          <div class="inline-row" style="gap:4px;flex-wrap:wrap;">
            {#each customVocab as tag (tag)}
              <span class="tag-chip">
                {tag}
                <button
                  type="button"
                  class="tag-chip-x"
                  title="Remove custom tag"
                  disabled={customVocabSaving}
                  onclick={() => handleRemoveCustomVocab(tag)}
                >×</button>
              </span>
            {/each}
          </div>
        {:else}
          <div class="muted" style="font-size:11px;">No custom tags added yet.</div>
        {/if}
      </div>
    </details>

    {#if w.scanning}
      <div id="org-tag-extract-banner" class="setup-card" style="border-color:var(--accent-border, var(--accent));">
        <div class="setup-row-between" style="gap:8px;">
          <strong style="font-size:12px;">Extracting AI Tags &amp; Watermarks</strong>
          <span class="mono" style="font-size:11px;color:var(--muted);">
            <span>{te?.metaText || ""}</span>
            <strong style="color:var(--accent);margin-left:6px;">{Math.round(te?.pct ?? 5)}%</strong>
          </span>
        </div>
        <div class="update-progress-track" style="margin-top:6px;">
          <div class="update-progress-fill" style="width:{(te?.pct ?? 5).toFixed(1)}%;"></div>
        </div>
        <div class="muted truncate" style="font-size:11px;margin-top:5px;">{te?.currentFile || "Preparing files…"}</div>
        {#if te && te.feed.length > 0}
          <div style="margin-top:6px;display:flex;flex-direction:column;gap:4px;border-top:1px solid var(--border);padding-top:6px;">
            {#each te.feed.slice(0, 5) as item, idx (`${item.file}-${idx}`)}
              <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;font-size:11px;">
                <span class="muted truncate" style="min-width:0;flex:1;">{item.file}</span>
                <span style="display:flex;gap:4px;flex-wrap:wrap;justify-content:flex-end;flex-shrink:0;">
                  {#if item.tags.length > 0}
                    {#each item.tags.slice(0, 5) as t (t)}
                      <span class="tag-chip" style="font-size:10px;padding:1px 6px;">{t}</span>
                    {/each}
                  {:else}
                    <span class="muted" style="font-size:10px;">No tags</span>
                  {/if}
                </span>
              </div>
            {/each}
          </div>
        {/if}
      </div>
    {/if}

    {#if w.tagSkipped.length > 0}
      <details class="setup-card">
        <summary>Skipped {w.tagSkipped.length.toLocaleString()} files while suggesting tags</summary>
        <ReviewPages label="skipped files" items={w.tagSkipped}>
          {#snippet children(skipped)}
            {#each skipped as reason}<p class="mono muted" style="overflow-wrap:anywhere">{reason}</p>{/each}
          {/snippet}
        </ReviewPages>
      </details>
    {/if}
    {#if w.tagSuggestions.length > 0}
      <div class="setup-card">
        <span class="setup-kicker">Suggested Tags · Learned from Your Tags ({w.tagSuggestions.length})</span>
        <ReviewPages label="tag suggestions" items={w.tagSuggestions}>
          {#snippet children(items)}
            <div class="sidebar-panel-stack" style="gap:8px;">
              {#each items as s (`${s.assetId}::${s.tagName}`)}
                {@const key = `${s.assetId}::${s.tagName}`}
                <div class="dedupe-member-row">
                  <div class="min-w-0" style="flex:1;">
                    <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
                      <strong style="font-size:12.5px;">{s.tagName}</strong>
                      <span class="badge badge-ok">{s.scorePct}%</span>
                      <span class="muted" style="font-size:11.5px;">{s.filename}</span>
                    </div>
                    <div class="muted truncate" style="font-size:11px;margin-top:2px;" title={s.reason}>{s.reason}</div>
                  </div>
                  <div class="inline-row" style="gap:6px;">
                    {#if s.jobId}
                      <button
                        type="button"
                        class="btn btn-sm btn-primary"
                        disabled={Boolean(busySuggestionKeys[key])}
                        onclick={() => s.jobId && handleAcceptSug(s.jobId, s.assetId, s.tagName)}
                      >Accept</button>
                    {/if}
                    <button
                      type="button"
                      class="btn btn-sm btn-ghost"
                      disabled={Boolean(busySuggestionKeys[key])}
                      onclick={() => handleDismissSug(s.assetId, s.tagName)}
                    >Dismiss</button>
                  </div>
                </div>
              {/each}
            </div>
          {/snippet}
        </ReviewPages>
      </div>
    {/if}

    {#if w.hits.length > 0}
      <div class="setup-card">
        <span class="setup-kicker">Detected Watermarks &amp; Text ({w.hits.length})</span>
        <div class="sidebar-panel-stack" style="gap:8px;">
          {#each w.hits as h, idx (`${h.path}-${h.timestampLabel}-${idx}`)}
            <div class="dedupe-member-row">
              <div class="min-w-0" style="flex:1;">
                <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
                  <strong style="font-size:12.5px;">{h.displayText}</strong>
                  <span class="badge badge-ok">{h.confidencePct}% conf</span>
                  <span class="badge">{h.classification}</span>
                </div>
                <div class="mono muted truncate" style="font-size:11px;margin-top:2px;">{h.path} @ {h.timestampLabel}</div>
              </div>
              <div class="inline-row" style="gap:6px;">
                {#if h.jobId && h.suggestedTag}
                  <button
                    type="button"
                    class="btn btn-sm btn-primary"
                    disabled={Boolean(busyWmTagKeys[`${h.jobId}::${h.suggestedTag}`])}
                    onclick={() => h.jobId && handleApplyWmTag(h.jobId, h.suggestedTag)}
                  >Tag "{h.suggestedTag}"</button>
                {/if}
              </div>
            </div>
          {/each}
        </div>
      </div>
    {:else}
      <div class="setup-card" style="padding:20px;text-align:center;">
        <strong style="font-size:13px;">No watermarks extracted for these files yet</strong>
        <p class="muted" style="font-size:12px;margin:4px 0 0;">Click <strong>Extract Watermarks</strong> above, or apply custom tags directly to any file below.</p>
      </div>
    {/if}

    <div class="setup-card">
      <div class="setup-row-between" style="flex-wrap:wrap;gap:8px;">
        <span class="setup-kicker" style="margin:0;">Collection Files &amp; Tags ({w.totalTabCount.toLocaleString()})</span>
        <div class="inline-row" style="gap:6px;">
          <input type="text" id="org-batch-tag-input" class="compact-sel" placeholder="Tag all / selected…" style="min-width:160px;" bind:value={batchTagText} />
          <button type="button" id="org-batch-tag-btn" class="btn btn-sm btn-secondary" disabled={batchTagBusy} onclick={handleBatchTag}>Apply Tag</button>
        </div>
      </div>
      {#if w.pager}
        {@render pagerBar(w.pager)}
      {/if}
      <div class="sidebar-panel-stack" style="gap:6px;margin-top:8px;">
        {#each w.files as f (f.id)}
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
          <div
            class="inline-row"
            data-org-job-card={f.id}
            style="justify-content:space-between;padding:8px 10px;border-radius:9px;background:var(--surface-2);border:1px solid {f.selected ? 'var(--accent-border)' : 'var(--border)'};gap:10px;cursor: default;"
            onclick={(ev) => {
              if ((ev.target as HTMLElement | null)?.closest("button, input")) return;
              w.onSelectCard(f.id);
            }}
          >
            <div class="min-w-0" style="flex:1;">
              <div class="inline-row" style="gap:6px;">
                <input
                  type="checkbox"
                  class="org-del-chk"
                  checked={f.checked}
                  onclick={(ev) => {
                    lastCheckShift = ev.shiftKey;
                  }}
                  onchange={(ev) => {
                    const shift = lastCheckShift;
                    lastCheckShift = false;
                    w.onToggleCheck(
                      f.id,
                      (ev.currentTarget as HTMLInputElement).checked,
                      shift,
                      getOrderedWatermarkIds()
                    );
                  }}
                />
                <strong style="font-size:12.5px;" class="truncate">{f.name}</strong>
              </div>
              {@render tagChipRow(f.id, f.tags, false, w.onUntag, w.onAddTag)}
            </div>
          </div>
        {/each}
      </div>
      {#if w.pager}
        {@render pagerBar(w.pager)}
      {/if}
      {#if w.sentinel}
        {@render loadMoreBar(w.sentinel)}
      {/if}
    </div>
  {:else if organizeState.activeSubtab === "faces" && organizeState.faces}
    {@const f = organizeState.faces}
    <div class="summary-hero-card">
      <div>
        <strong style="font-size:14px;">People &amp; Face Grouping</strong>
        <div class="muted" style="font-size:12px;margin-top:3px;">Detects &amp; clusters faces locally on your Mac. Name a person once to automatically apply their <code class="mono">person:Name</code> tag to all matching clips.</div>
      </div>
      <div class="inline-row" style="gap:8px;">
        <button
          type="button"
          id="org-face-scan"
          class="btn btn-sm btn-primary"
          disabled={f.scanning || !f.hasJobs || !f.facesEnabled}
          title={!f.facesEnabled ? "Enable Anonymous Face Grouping in the Rules sidebar first" : !f.hasJobs ? "Attach videos or images first" : ""}
          onclick={f.onScan}
        >{f.scanning ? "Detecting Faces…" : "Detect People"}</button>
      </div>
    </div>
    {#if f.clusters.length === 0}
      <div class="setup-card" style="padding:24px;text-align:center;">
        <strong style="font-size:13px;">{!f.facesEnabled ? "Anonymous Face Grouping is currently disabled" : "No face clusters detected in this tab yet"}</strong>
        <p class="muted" style="font-size:12px;margin:4px 0 0;">
          {#if !f.facesEnabled}
            Enable <strong>Anonymous Face Grouping</strong> in the Rules sidebar on the right to detect and group recurring faces locally.
          {:else}
            Click <strong>Detect People</strong> above to sample frames &amp; group recurring faces privately offline.
          {/if}
        </p>
      </div>
    {:else}
      <div class="face-cluster-grid">
        {#each f.clusters as grp (grp.groupId)}
          <div class="face-cluster-card">
            <div class="inline-row" style="gap:10px;">
              <img class="face-crop-thumb" src={grp.cropPath ? (faceCropUrls[grp.cropPath] || "") : ""} alt="Face sample" />
              <div class="min-w-0" style="flex:1;">
                <div style="font-size:12.5px;font-weight:700;">{grp.label || "Unnamed Person"}</div>
                <div class="muted tabular-nums" style="font-size:11px;">
                  {grp.observationCount} sighting{grp.observationCount === 1 ? "" : "s"} · {grp.matchedCount} file{grp.matchedCount === 1 ? "" : "s"}
                </div>
              </div>
            </div>
            <div class="inline-row" style="gap:6px;">
              <input
                type="text"
                class="full-input"
                placeholder="Enter person name…"
                value={faceNameDrafts[grp.groupId] ?? grp.label}
                oninput={(ev) => {
                  faceNameDrafts[grp.groupId] = (ev.currentTarget as HTMLInputElement).value;
                }}
              />
              <button
                type="button"
                class="btn btn-sm btn-primary"
                disabled={Boolean(faceLabelBusy[grp.groupId])}
                onclick={() => handleLabelFace(grp)}
              >Name &amp; Tag</button>
            </div>
            <div class="inline-row" style="gap:4px;flex-wrap:wrap;">
              {#each grp.sampleJobs as mj (mj.id)}
                <button type="button" class="tag-chip" style="cursor: default;" onclick={() => f.onPreviewJob(mj.id)}>{mj.name}</button>
              {/each}
            </div>
          </div>
        {/each}
      </div>
    {/if}
  {:else if organizeState.activeSubtab === "folder" && organizeState.folder}
    {@const fl = organizeState.folder}
    <div class="summary-hero-card">
      <div>
        <strong style="font-size:14px;">Sort Files Into Folder by Tag</strong>
        <div class="muted" style="font-size:12px;margin-top:3px;">Pick any watermark, person, or custom tag and move (or copy) matching files into a target folder using a reviewed, atomic plan.</div>
      </div>
    </div>
    <div class="setup-card">
      <span class="setup-kicker">1. Pick Tag &amp; Destination Folder</span>
      {#if fl.availTags.length > 0}
        <div class="inline-row" style="gap:6px;flex-wrap:wrap;">
          {#each fl.availTags as t (t)}
            <button type="button" class="pill-filter-btn" class:active={fl.selectedTag === t} onclick={() => fl.onPickTag(t)}>{t}</button>
          {/each}
        </div>
      {:else}
        <p class="muted" style="font-size:12px;margin:0;">No tags found on files in this tab yet. Add tags in Largest, Watermarks, or People first.</p>
      {/if}
      <div class="seg-pair-grid">
        <div class="field-block">
          <label class="field-label" for="org-move-tag">Selected Tag</label>
          <input
            id="org-move-tag"
            class="full-input"
            type="text"
            value={fl.selectedTag}
            placeholder="e.g. person:Alex or channel..."
            oninput={(ev) => fl.onTagInput((ev.currentTarget as HTMLInputElement).value)}
          />
        </div>
        <div class="field-block">
          <label class="field-label" for="org-move-dest">Destination Folder</label>
          <div class="inline-row" style="gap:6px;">
            <input
              id="org-move-dest"
              class="full-input mono"
              type="text"
              value={fl.targetDir}
              placeholder="/path/to/target/folder"
              oninput={(ev) => fl.onDestInput((ev.currentTarget as HTMLInputElement).value)}
            />
            <button type="button" id="org-move-browse" class="btn btn-sm btn-secondary" onclick={fl.onBrowse}>Browse…</button>
          </div>
        </div>
      </div>
      <div class="seg-pair-grid" style="margin-top:4px;">
        <label class="check-row" style="gap:8px;">
          <input
            type="checkbox"
            id="org-move-subfolders"
            class="switch-chk"
            checked={fl.preserveSubfolders}
            onchange={(ev) => fl.onToggleSubfolders((ev.currentTarget as HTMLInputElement).checked)}
          />
          <span>Preserve original subfolders inside target</span>
        </label>
        <div class="field-block">
          <label class="field-label" for="org-move-collision">Filename Collisions</label>
          <select
            id="org-move-collision"
            class="compact-sel"
            style="width:100%;"
            value={fl.collisionPolicy}
            onchange={(ev) => {
              const v = (ev.currentTarget as HTMLSelectElement).value;
              if (v === "keep_existing" || v === "number" || v === "skip") fl.onCollisionChange(v);
            }}
          >
            <option value="keep_existing">Keep existing (skip &amp; warn — safest)</option>
            <option value="number">Auto-number duplicates (e.g. clip (1).mp4)</option>
            <option value="skip">Skip conflicting files silently</option>
          </select>
        </div>
      </div>
      <div class="setup-row-between" style="flex-wrap:wrap;gap:8px;">
        <label class="check-row" style="gap:8px;">
          <input
            type="checkbox"
            id="org-move-copy"
            class="switch-chk"
            checked={fl.copyOnly}
            onchange={(ev) => fl.onToggleCopy((ev.currentTarget as HTMLInputElement).checked)}
          />
          <span>Copy files instead of moving them</span>
        </label>
        <div class="inline-row" style="gap:8px;">
          <button
            type="button"
            id="org-move-preview"
            class="btn btn-sm btn-secondary"
            disabled={fl.running || !fl.selectedTag.trim() || !fl.targetDir.trim()}
            title={!fl.selectedTag.trim() || !fl.targetDir.trim() ? "Select a tag and destination folder first" : ""}
            onclick={fl.onPreview}
          >{fl.running ? "Working…" : "Preview Matching Files"}</button>
          {#if fl.preview && fl.preview.validCount > 0 && fl.preview.planId}
            <button type="button" id="org-move-exec" class="btn btn-sm btn-primary" disabled={fl.running} onclick={fl.onExecute}>
              {fl.running ? (fl.copyOnly ? "Copying…" : "Moving…") : `${fl.copyOnly ? "Copy" : "Move"} ${fl.preview.validCount} Matching File(s)`}
            </button>
          {/if}
        </div>
      </div>
    </div>
    {#if fl.preview}
      <div class="setup-card">
        <span class="setup-kicker">Preview ({fl.preview.items.length} file{fl.preview.items.length === 1 ? "" : "s"} matched "{fl.preview.tag}")</span>
        {#if fl.preview.items.length === 0}
          <p class="muted" style="font-size:12px;margin:0;">No files in this tab carry the tag "{fl.preview.tag}".</p>
        {:else}
          <table class="table-simple">
            <thead><tr><th>File</th><th>Destination</th><th>Size</th><th>Status</th></tr></thead>
            <tbody>
              {#each fl.preview.items as it, idx (`${it.filename}-${idx}`)}
                <tr>
                  <td>
                    <strong>{it.filename}</strong>
                    {#if it.crossVolume}
                      <span class="badge">Cross-vol</span>
                    {/if}
                  </td>
                  <td class="mono muted truncate" style="max-width:260px;">{it.newPath}</td>
                  <td class="tabular-nums">{it.sizeLabel}</td>
                  <td>
                    {#if it.copiedOriginalRetained}
                      <span class="badge badge-warn">Copied; original retained</span>
                    {:else if it.valid}
                      <span class="badge badge-ok">Ready</span>
                    {:else}
                      <span class="badge badge-err">{it.error || "Skipped"}</span>
                    {/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        {/if}
      </div>
    {/if}
  {/if}
</div>
