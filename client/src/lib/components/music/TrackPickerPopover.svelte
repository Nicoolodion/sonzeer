<script lang="ts">
  import { onMount } from 'svelte';
  import { Check, Music, Search, X } from 'lucide-svelte';
  import { toast } from 'svelte-sonner';

  import { catalog, library, playlists as playlistsApi } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import type { Track } from '$lib/api/types';
  import Cover from './Cover.svelte';
  import Spinner from '$lib/components/primitives/Spinner.svelte';

  let {
    anchor,
    playlistId,
    existingIds = [],
    onclose,
    onsaved
  }: {
    anchor: { left: number; right: number; top: number; bottom: number };
    playlistId: string;
    existingIds?: string[];
    onclose: () => void;
    onsaved?: () => void;
  } = $props();

  let query = $state('');
  let results = $state<Track[]>([]);
  let loading = $state(true);
  let searching = $state(false);
  let saving = $state(false);
  let selected = $state<Set<string>>(new Set());
  let source = $state<'library' | 'search'>('library');
  let lastQuery = '';
  let requestSeq = 0;
  let searchInput = $state<HTMLInputElement | null>(null);

  const position = $derived.by(() => {
    if (typeof window === 'undefined') return '';
    const margin = 8;
    const width = Math.min(352, window.innerWidth - margin * 2);
    const maxHeight = Math.min(520, window.innerHeight - margin * 2);
    const left = Math.min(
      Math.max(margin, anchor.right - width),
      window.innerWidth - width - margin
    );
    const spaceBelow = window.innerHeight - anchor.bottom - margin;
    const placeAbove = spaceBelow < 320 && anchor.top > spaceBelow;
    const top = placeAbove
      ? Math.max(margin, anchor.top - maxHeight - 6)
      : Math.min(anchor.bottom + 6, window.innerHeight - maxHeight - margin);
    return `left:${left}px; top:${top}px; width:${width}px; max-height:${maxHeight}px`;
  });

  onMount(() => {
    searchInput?.focus();
    void loadLibrary();
  });

  async function loadLibrary() {
    const seq = ++requestSeq;
    loading = true;
    searching = false;
    try {
      const page = await library.list({ limit: 60, sort: 'added_at' });
      if (seq !== requestSeq) return;
      results = page.items;
      source = 'library';
    } catch (error) {
      if (seq === requestSeq) toast.error(errorMessage(error));
    } finally {
      if (seq === requestSeq) loading = false;
    }
  }

  async function searchTracks(term: string) {
    const seq = ++requestSeq;
    searching = true;
    loading = false;
    try {
      const found = await catalog.search(term);
      if (seq !== requestSeq) return;
      results = found.tracks;
      source = 'search';
    } catch (error) {
      if (seq === requestSeq) toast.error(errorMessage(error));
    } finally {
      if (seq === requestSeq) searching = false;
    }
  }

  $effect(() => {
    const next = query.trim();
    if (next === lastQuery) return;
    const timer = setTimeout(() => {
      lastQuery = next;
      if (next.length < 2) void loadLibrary();
      else void searchTracks(next);
    }, 320);
    return () => clearTimeout(timer);
  });

  function toggle(trackId: string) {
    if (existingIds.includes(trackId)) return;
    const next = new Set(selected);
    if (next.has(trackId)) next.delete(trackId);
    else next.add(trackId);
    selected = next;
  }

  async function save() {
    if (selected.size === 0 || saving) return;
    saving = true;
    try {
      const result = await playlistsApi.addTracks(playlistId, [...selected]);
      if (result.added.length > 0) {
        toast.success(
          `Added ${result.added.length} ${result.added.length === 1 ? 'song' : 'songs'}`
        );
      } else {
        toast.info('Those songs are already in the playlist');
      }
      onsaved?.();
      onclose();
    } catch (error) {
      toast.error(errorMessage(error));
      saving = false;
    }
  }
</script>

<svelte:window
  onkeydown={(event) => {
    if (event.key === 'Escape') onclose();
  }}
/>

<button class="backdrop" aria-label="Close song picker" onclick={onclose}></button>

<div class="picker panel" role="dialog" aria-label="Add songs" style={position}>
  <header>
    <div class="heading">
      <p class="eyebrow">Add songs</p>
      <p class="subtitle">
        {source === 'search' ? 'Catalog results' : 'From your library'}
      </p>
    </div>
    <button class="icon" onclick={onclose} aria-label="Close"><X size={15} /></button>
  </header>

  <label class="search">
    <Search size={15} />
    <input
      bind:this={searchInput}
      bind:value={query}
      placeholder="Search your library or catalog"
    />
    {#if searching}<Spinner size={14} />{/if}
  </label>

  <div class="list">
    {#if loading}
      <div class="state"><Spinner size={16} /></div>
    {:else if results.length === 0}
      <p class="state empty">
        {source === 'search'
          ? 'No songs match that search.'
          : 'Your library is empty. Save or import songs first.'}
      </p>
    {:else}
      {#each results as track (track.id)}
        {@const already = existingIds.includes(track.id)}
        <button
          class="row"
          class:on={selected.has(track.id)}
          class:already
          onclick={() => toggle(track.id)}
          disabled={already}
        >
          <span class="art">
            <Cover kind="track" id={track.id} size={128} alt={track.title} radius="7px" />
          </span>
          <span class="meta">
            <span class="title">{track.title}</span>
            <span class="sub">{track.artist ?? 'Unknown artist'}</span>
          </span>
          {#if already}
            <span class="tag">In playlist</span>
          {:else}
            <span class="check"
              >{#if selected.has(track.id)}<Check size={12} />{/if}</span
            >
          {/if}
        </button>
      {/each}
    {/if}
  </div>

  <footer>
    <span class="hint">
      {#if selected.size === 0}
        Pick one or more songs
      {:else}
        {selected.size} selected
      {/if}
    </span>
    <div class="actions">
      <button class="ghost" onclick={onclose}>Cancel</button>
      <button class="primary" onclick={save} disabled={selected.size === 0 || saving}>
        {#if saving}<Spinner size={13} />{:else}<Music size={13} />{/if}
        Add
      </button>
    </div>
  </footer>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 70;
    border: 0;
    padding: 0;
    background: transparent;
    cursor: default;
  }
  .picker {
    position: fixed;
    z-index: 71;
    display: flex;
    flex-direction: column;
    border-radius: var(--radius-lg);
    padding: 10px;
    background: color-mix(in oklab, var(--surface-1) 94%, transparent);
    border: 1px solid var(--border);
    box-shadow: var(--shadow-2);
    backdrop-filter: blur(18px) saturate(1.1);
    animation: pop var(--motion-base) var(--ease-out-soft);
  }
  @keyframes pop {
    from {
      opacity: 0;
      transform: translateY(-4px) scale(0.98);
    }
    to {
      opacity: 1;
      transform: none;
    }
  }
  header {
    display: flex;
    align-items: start;
    justify-content: space-between;
    gap: 8px;
    padding: 4px 4px 8px;
  }
  .eyebrow {
    margin: 0;
    font-size: 10px;
    text-transform: uppercase;
    letter-spacing: 0.16em;
    color: var(--accent);
  }
  .subtitle {
    margin: 3px 0 0;
    font-size: 12px;
    color: var(--text-muted);
  }
  .icon {
    width: 26px;
    height: 26px;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: 7px;
    background: none;
    color: var(--text-faint);
    cursor: pointer;
    flex: none;
  }
  .icon:hover {
    background: var(--surface-2);
    color: var(--text);
  }
  .search {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0 2px 8px;
    padding: 8px 10px;
    border: 1px solid var(--border);
    border-radius: 9px;
    background: var(--surface-2);
    color: var(--text-faint);
  }
  .search input {
    flex: 1;
    min-width: 0;
    border: 0;
    background: none;
    color: var(--text);
    font: inherit;
    font-size: 13px;
    outline: none;
  }
  .list {
    display: grid;
    gap: 2px;
    overflow-y: auto;
    min-height: 0;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    padding: 6px;
    border: 0;
    border-radius: 10px;
    background: none;
    color: var(--text);
    text-align: left;
    cursor: pointer;
  }
  .row:hover:not(:disabled) {
    background: var(--surface-2);
  }
  .row.on {
    background: var(--accent-soft);
  }
  .row.already {
    cursor: default;
    opacity: 0.55;
  }
  .art {
    width: 38px;
    height: 38px;
    flex: none;
    border-radius: 7px;
    overflow: hidden;
  }
  .meta {
    display: grid;
    min-width: 0;
    flex: 1;
  }
  .title {
    font-size: 13px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .sub {
    margin-top: 1px;
    font-size: 11px;
    color: var(--text-faint);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .check {
    width: 17px;
    height: 17px;
    flex: none;
    border-radius: 5px;
    border: 1px solid var(--border-strong);
    display: grid;
    place-items: center;
    color: var(--accent-contrast);
  }
  .row.on .check {
    background: var(--accent);
    border-color: transparent;
  }
  .tag {
    flex: none;
    padding: 2px 7px;
    border-radius: 999px;
    border: 1px solid var(--border);
    color: var(--text-faint);
    font-size: 10px;
  }
  .state {
    display: grid;
    place-items: center;
    padding: 22px;
  }
  .state.empty {
    margin: 0;
    padding: 20px 12px;
    font-size: 12.5px;
    color: var(--text-faint);
    text-align: center;
  }
  footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 9px 4px 2px;
    margin-top: 6px;
    border-top: 1px solid var(--border);
  }
  .hint {
    font-size: 11.5px;
    color: var(--text-faint);
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .primary,
  .ghost {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font: inherit;
    font-size: 12px;
    cursor: pointer;
    border-radius: 999px;
  }
  .primary {
    padding: 7px 14px;
    border: 0;
    background: var(--accent);
    color: var(--accent-contrast);
    font-weight: 600;
  }
  .primary:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .ghost {
    padding: 6px 10px;
    border: 1px solid transparent;
    background: none;
    color: var(--text-muted);
  }
  .ghost:hover {
    color: var(--text);
  }
</style>
