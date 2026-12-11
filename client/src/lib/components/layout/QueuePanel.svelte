<script lang="ts">
  import { useQueryClient } from '@tanstack/svelte-query';
  import { ChevronDown, ChevronUp, X } from 'lucide-svelte';
  import { toast } from 'svelte-sonner';

  import { player as playerApi, playlists as playlistsApi } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { formatDuration } from '$lib/audio/format';
  import { player } from '$lib/stores/player.svelte';
  import { ui } from '$lib/stores/ui.svelte';

  const queryClient = useQueryClient();
  let saveOpen = $state(false);
  let playlistName = $state('');
  let saving = $state(false);

  async function jump(orderPos: number) {
    await playerApi.jump(orderPos).catch((error) => toast.error(errorMessage(error)));
  }

  async function remove(itemIndex: number) {
    await playerApi.remove(itemIndex).catch((error) => toast.error(errorMessage(error)));
  }

  async function move(from: number, to: number) {
    if (to < 0 || to >= ordered.length) return;
    await playerApi.move(from, to).catch((error) => toast.error(errorMessage(error)));
  }

  async function clear() {
    await playerApi.clear().catch((error) => toast.error(errorMessage(error)));
  }

  function openSave() {
    playlistName = '';
    saveOpen = true;
  }

  function closeSave() {
    saveOpen = false;
    playlistName = '';
  }

  async function saveAsPlaylist() {
    const name = playlistName.trim();
    if (!name || saving) return;
    const trackIds = ordered.map((row) => row.item.track_id);
    if (trackIds.length === 0) return;

    saving = true;
    try {
      const created = await playlistsApi.create({ name });
      for (let offset = 0; offset < trackIds.length; offset += 500) {
        await playlistsApi.addTracks(created.id, trackIds.slice(offset, offset + 500));
      }
      toast.success(
        `Saved ${trackIds.length} ${trackIds.length === 1 ? 'track' : 'tracks'} to ${name}`
      );
      void queryClient.invalidateQueries({ queryKey: ['playlists'] });
      closeSave();
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      saving = false;
    }
  }

  const ordered = $derived(
    player.order
      .map((itemIndex, orderPos) => ({ itemIndex, orderPos, item: player.queue[itemIndex] }))
      .filter((row) => row.item)
  );
</script>

{#if ui.queueOpen}
  <aside class="queue panel">
    <header>
      <div>
        <p class="label">Up next</p>
        <h3>Queue</h3>
      </div>
      <div class="actions">
        <button class="text" onclick={openSave} disabled={ordered.length === 0}>Save</button>
        <button class="text" onclick={clear}>Clear</button>
        <button class="icon" onclick={() => (ui.queueOpen = false)} aria-label="Close queue"
          ><X size={16} /></button
        >
      </div>
    </header>

    {#if saveOpen}
      <form
        class="save-form"
        onsubmit={(event) => {
          event.preventDefault();
          void saveAsPlaylist();
        }}
      >
        <input
          bind:value={playlistName}
          placeholder="Playlist name"
          aria-label="Playlist name"
          disabled={saving}
        />
        <button class="text" type="submit" disabled={saving || !playlistName.trim()}>
          {saving ? 'Saving…' : 'Create'}
        </button>
        <button class="text" type="button" onclick={closeSave} disabled={saving}>Cancel</button>
      </form>
    {/if}

    {#if ordered.length === 0}
      <p class="empty">The queue is empty.</p>
    {:else}
      <ol>
        {#each ordered as row (row.itemIndex)}
          <li class:current={player.current === row.itemIndex}>
            <div class="moves">
              <button
                class="move"
                onclick={() => move(row.orderPos, row.orderPos - 1)}
                disabled={row.orderPos === 0}
                aria-label="Move up"
              >
                <ChevronUp size={12} />
              </button>
              <button
                class="move"
                onclick={() => move(row.orderPos, row.orderPos + 1)}
                disabled={row.orderPos === ordered.length - 1}
                aria-label="Move down"
              >
                <ChevronDown size={12} />
              </button>
            </div>
            <button class="item" onclick={() => jump(row.orderPos)}>
              <span class="title">{row.item.title}</span>
              <span class="sub">{row.item.artist || 'Unknown artist'}</span>
            </button>
            <span class="duration tabular">{formatDuration(row.item.duration_ms)}</span>
            <button
              class="remove"
              onclick={() => remove(row.itemIndex)}
              aria-label="Remove from queue"><X size={13} /></button
            >
          </li>
        {/each}
      </ol>
    {/if}
  </aside>
{/if}

<style>
  .queue {
    position: fixed;
    top: 58px;
    right: 0;
    bottom: 64px;
    width: min(380px, 92vw);
    z-index: 40;
    border-left: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    background: color-mix(in oklab, var(--surface-1) 94%, transparent);
    box-shadow: var(--shadow-1);
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: start;
    padding: 16px 16px 10px;
    border-bottom: 1px solid var(--border);
  }
  .label {
    margin: 0 0 2px;
    font-size: 10px;
    text-transform: uppercase;
    letter-spacing: 0.16em;
    color: var(--text-faint);
  }
  h3 {
    margin: 0;
    font-family: var(--font-serif);
    font-weight: 400;
    font-size: 22px;
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .text {
    background: none;
    border: 0;
    color: var(--text-muted);
    font-size: 12px;
    cursor: pointer;
  }
  .text:disabled {
    color: var(--text-faint);
    cursor: default;
    opacity: 0.7;
  }
  .icon {
    background: none;
    border: 0;
    color: var(--text-muted);
    cursor: pointer;
    display: grid;
    place-items: center;
    width: 44px;
    height: 44px;
    border-radius: 9px;
  }
  .icon:hover {
    background: var(--surface-2);
    color: var(--text);
  }
  .save-form {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 10px 16px;
    border-bottom: 1px solid var(--border);
  }
  .save-form input {
    flex: 1;
    min-width: 0;
    padding: 7px 10px;
    border: 1px solid var(--border);
    border-radius: 9px;
    background: var(--surface-2);
    color: var(--text);
    font: inherit;
    font-size: 12.5px;
    outline: none;
  }
  .save-form input:focus {
    border-color: var(--border-strong);
  }
  ol {
    list-style: none;
    margin: 0;
    padding: 8px;
    overflow-y: auto;
    display: grid;
    gap: 2px;
  }
  li {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 8px;
    border-radius: 8px;
  }
  li:hover {
    background: var(--surface-2);
  }
  li.current .title {
    color: var(--accent);
  }
  .moves {
    display: grid;
    gap: 1px;
    flex: none;
  }
  .move {
    width: 20px;
    height: 16px;
    display: grid;
    place-items: center;
    padding: 0;
    border: 0;
    border-radius: 5px;
    background: none;
    color: var(--text-faint);
    cursor: pointer;
  }
  .move:hover:not(:disabled) {
    background: var(--surface-3);
    color: var(--text);
  }
  .move:disabled {
    opacity: 0.3;
    cursor: default;
  }
  .item {
    flex: 1;
    min-width: 0;
    text-align: left;
    background: none;
    border: 0;
    cursor: pointer;
    display: grid;
    gap: 1px;
    padding: 0;
    color: var(--text);
  }
  .title {
    font-size: 13px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .sub {
    font-size: 11px;
    color: var(--text-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .duration {
    font-size: 10.5px;
    color: var(--text-faint);
  }
  .remove {
    background: none;
    border: 0;
    color: var(--text-faint);
    cursor: pointer;
    opacity: 0;
    display: grid;
    place-items: center;
  }
  li:hover .remove,
  .remove:focus-visible {
    opacity: 1;
  }
  .empty {
    padding: 24px 16px;
    color: var(--text-faint);
    font-size: 13px;
  }
  @media (max-width: 900px) {
    .queue {
      top: 0;
      bottom: 0;
      width: min(400px, 100%);
    }
    header {
      padding-top: calc(16px + env(safe-area-inset-top));
      padding-left: max(16px, env(safe-area-inset-left));
      padding-right: max(16px, env(safe-area-inset-right));
    }
    ol {
      padding-bottom: calc(8px + env(safe-area-inset-bottom));
    }
    .empty {
      padding-bottom: calc(24px + env(safe-area-inset-bottom));
    }
  }
</style>
