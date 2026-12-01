<script lang="ts">
  import { X } from 'lucide-svelte';
  import { toast } from 'svelte-sonner';

  import { player as playerApi } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { formatDuration } from '$lib/audio/format';
  import { player } from '$lib/stores/player.svelte';
  import { ui } from '$lib/stores/ui.svelte';

  async function jump(index: number) {
    await playerApi.jump(index).catch((error) => toast.error(errorMessage(error)));
  }

  async function remove(index: number) {
    await playerApi.remove(index).catch((error) => toast.error(errorMessage(error)));
  }

  async function clear() {
    await playerApi.clear().catch((error) => toast.error(errorMessage(error)));
  }

  const ordered = $derived(
    player.order.map((index) => ({ index, item: player.queue[index] })).filter((row) => row.item)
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
        <button class="text" onclick={clear}>Clear</button>
        <button class="icon" onclick={() => (ui.queueOpen = false)} aria-label="Close queue"
          ><X size={16} /></button
        >
      </div>
    </header>

    {#if ordered.length === 0}
      <p class="empty">The queue is empty.</p>
    {:else}
      <ol>
        {#each ordered as row (row.index)}
          <li class:current={player.current === row.index}>
            <button class="item" onclick={() => jump(row.index)}>
              <span class="title">{row.item.title}</span>
              <span class="sub">{row.item.artist || 'Unknown artist'}</span>
            </button>
            <span class="duration tabular">{formatDuration(row.item.duration_ms)}</span>
            <button class="remove" onclick={() => remove(row.index)} aria-label="Remove from queue"
              ><X size={13} /></button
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
  .icon {
    background: none;
    border: 0;
    color: var(--text-muted);
    cursor: pointer;
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border-radius: 7px;
  }
  .icon:hover {
    background: var(--surface-2);
    color: var(--text);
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
  li:hover .remove {
    opacity: 1;
  }
  .empty {
    padding: 24px 16px;
    color: var(--text-faint);
    font-size: 13px;
  }
</style>
