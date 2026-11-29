<script lang="ts">
  import type { Profile } from '../app-domain';

  let { profiles, save, remove }: {
    profiles: readonly Profile[];
    save: (profile: Profile) => Promise<void>;
    remove: (profile: Profile) => Promise<void>;
  } = $props();

  let pending = $state<string | null>(null);
  let error = $state('');

  async function apply(profile: Profile, command: (profile: Profile) => Promise<void>) {
    pending = profile.id;
    error = '';
    try {
      await command(profile);
    } catch (reason) {
      error = String(reason);
    } finally {
      pending = null;
    }
  }
</script>

<div class="sidebar-panel-stack">
  {#if error}<p class="banner-card warn" role="status">{error}</p>{/if}
  {#each profiles as profile (profile.id)}
    <div class="setup-row-between" style="padding:8px 10px;border:1px solid var(--border);border-radius:8px;font-size:12px;">
      <span>
        <strong>{profile.name}</strong>
        <span class="muted">({profile.recipe.family === 'remux' ? 'Remux' : `${profile.recipe.codec.toUpperCase()} CRF ${profile.recipe.crf}`})</span>
      </span>
      <div class="inline-row" style:gap="4px">
        <button type="button" class="btn btn-sm" data-upd disabled={pending !== null} onclick={() => apply(profile, save)}>Update</button>
        <button type="button" class="btn btn-sm btn-danger-outline" data-del disabled={pending !== null} onclick={() => apply(profile, remove)}>Delete</button>
      </div>
    </div>
  {:else}
    <p class="muted">No saved profiles.</p>
  {/each}
</div>
