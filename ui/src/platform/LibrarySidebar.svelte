<script lang="ts">
  import ReviewPages from "../components/ReviewPages.svelte";
  import { formatBytes } from '../format-media';
  import { platformUi } from './platform-ui.svelte';

  const sb = $derived(platformUi.sidebar);
</script>

<aside id="lib-sidebar" class="lib-sidebar">
  <div class="sb-section">
    <div class="sb-header"><span>Drives &amp; Volumes</span></div>
    <div id="lib-volumes-list" class="sb-list">
      {#each sb.volumes as v (v.mount_point)}
        <div class="sb-item">
          <span>
            <span
              class="dot"
              class:ok={v.is_online}
              class:err={!v.is_online}
              style="display:inline-block;margin-right:5px"
            ></span>{v.mount_point}
          </span>
          <span class="muted">{v.is_online ? formatBytes(v.free_bytes) : 'Offline'}</span>
        </div>
      {/each}
    </div>
  </div>

  <div class="sb-section">
    <div class="sb-header"><span>Library Roots</span></div>
    <div id="lib-roots-list" class="sb-list">
      <button
        type="button"
        class="sb-item"
        class:active={!sb.activeRootId && !sb.activeCollectionId}
        onclick={() => sb.onSelectAll()}
      >All Indexed Media</button>
      {#each sb.roots as r (r.id)}
        <div class="sb-item" class:active={sb.activeRootId === r.id}>
          <button
            type="button"
            class="btn-link-plain"
            title={r.path}
            style="flex:1;overflow:hidden;text-overflow:ellipsis;text-align:left;background:none;border:0;color:inherit;font:inherit;padding:0;cursor: default;"
            onclick={() => sb.onSelectRoot(r.id)}
          >{r.label || r.path}</button>
          <button
            type="button"
            class="btn btn-ghost btn-sm"
            title="Rescan root"
            onclick={(e) => { e.stopPropagation(); sb.onRescanRoot(r.id); }}
          >↻</button>
          <button
            type="button"
            class="btn btn-ghost btn-sm"
            title="Remove root from catalog"
            aria-label={`Remove library root ${r.label || r.path}`}
            onclick={(e) => { e.stopPropagation(); sb.onRemoveRoot(r); }}
          >×</button>
        </div>
      {/each}
    </div>
  </div>

  <div class="sb-section">
    <div class="sb-header"><span>Virtual Collections</span></div>
    <div id="lib-collections-list" class="sb-list">
      {#each sb.collections as c (c.id)}
        <div class="sb-item" class:active={sb.activeCollectionId === c.id}>
          <button
            type="button"
            style="flex:1;text-align:left;background:none;border:0;color:inherit;font:inherit;padding:0;cursor: default;"
            onclick={() => sb.onSelectCollection(c)}
          >{c.name}</button>
          {#if !c.is_builtin}
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              title="Delete collection"
              onclick={(e) => { e.stopPropagation(); sb.onDeleteCollection(c.id); }}
            >×</button>
          {/if}
        </div>
      {/each}
    </div>
  </div>

  <div class="sb-section">
    <div class="sb-header" style="display:flex;justify-content:space-between;align-items:center">
      <span>Tags</span>
      <button
        id="btn-manage-tags"
        class="btn btn-ghost btn-sm"
        type="button"
        title="Merge tags or add aliases"
        style="padding:1px 5px;font-size:10px"
        onclick={() => sb.onManageTags()}
      >Manage</button>
    </div>
    <ReviewPages label="tags" items={sb.tags} size={40}>
      {#snippet children(tags)}
        <div id="lib-tags-list" class="sb-list">
          {#each tags as t (t.name)}
            <button
              type="button"
              class="sb-item"
              class:active={sb.includeTags.includes(t.name)}
              onclick={() => sb.onToggleTag(t.name)}
            >
              <span>{t.name}</span>
              <span class="muted">{t.usage_count}</span>
            </button>
          {/each}
        </div>
      {/snippet}
    </ReviewPages>
  </div>
</aside>
