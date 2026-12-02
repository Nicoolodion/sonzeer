<script lang="ts">
  import { goto } from '$app/navigation';
  import { createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { Plus, Search, X } from 'lucide-svelte';
  import { toast } from 'svelte-sonner';

  import { playlists as playlistsApi } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { queries } from '$lib/api/queries';
  import type { Playlist } from '$lib/api/types';
  import { profile } from '$lib/stores/profile.svelte';
  import Cover from './Cover.svelte';
  import Spinner from '$lib/components/primitives/Spinner.svelte';

  let {
    anchor,
    trackIds,
    title = 'Add to playlist',
    subtitle = '',
    onclose,
    onadded
  }: {
    anchor: { left: number; right: number; top: number; bottom: number };
    trackIds: string[];
    title?: string;
    subtitle?: string;
    onclose: () => void;
    onadded?: (playlistId: string) => void;
  } = $props();

  const queryClient = useQueryClient();
  const profileId = $derived(profile.profile?.id ?? '');
  const list = createQuery(() => ({
    ...queries.playlists(profileId),
    enabled: !!profileId
  }));

  let filter = $state('');
  let busyId = $state<string | null>(null);

  const items = $derived(list.data?.items ?? []);
  const filtered = $derived.by(() => {
    const needle = filter.trim().toLowerCase();
    if (!needle) return items;
    return items.filter((playlist) => playlist.name.toLowerCase().includes(needle));
  });

  const position = $derived.by(() => {
    if (typeof window === 'undefined') return '';
    const margin = 8;
    const width = Math.min(304, window.innerWidth - margin * 2);
    const maxHeight = Math.min(430, window.innerHeight - margin * 2);
    const left = Math.min(
      Math.max(margin, anchor.right - width),
      window.innerWidth - width - margin
    );
    const spaceBelow = window.innerHeight - anchor.bottom - margin;
    const placeAbove = spaceBelow < 260 && anchor.top > spaceBelow;
    const top = placeAbove
      ? Math.max(margin, anchor.top - maxHeight - 6)
      : Math.min(anchor.bottom + 6, window.innerHeight - maxHeight - margin);
    return `left:${left}px; top:${top}px; width:${width}px; max-height:${maxHeight}px`;
  });

  async function add(playlist: Playlist) {
    if (busyId) return;
    busyId = playlist.id;
    try {
      const result = await playlistsApi.addTracks(playlist.id, trackIds);
      if (result.added.length > 0) {
        toast.success(`Added to ${playlist.name}`);
      } else {
        toast.info(`Already in ${playlist.name}`);
      }
      void queryClient.invalidateQueries({ queryKey: ['playlist', profileId, playlist.id] });
      void queryClient.invalidateQueries({
        queryKey: ['playlist-tracks', profileId, playlist.id]
      });
      void queryClient.invalidateQueries({ queryKey: ['playlists', profileId] });
      onadded?.(playlist.id);
      onclose();
    } catch (error) {
      toast.error(errorMessage(error));
      busyId = null;
    }
  }
</script>

<svelte:window
  onkeydown={(event) => {
    if (event.key === 'Escape') onclose();
  }}
/>

<button class="backdrop" aria-label="Close playlist picker" onclick={onclose}></button>

<div class="picker panel" role="dialog" aria-label={title} style={position}>
  <header>
    <div class="heading">
      <p class="eyebrow">{title}</p>
      {#if subtitle}<p class="subtitle">{subtitle}</p>{/if}
    </div>
    <button class="icon" onclick={onclose} aria-label="Close"><X size={15} /></button>
  </header>

  {#if items.length > 6}
    <label class="filter">
      <Search size={14} />
      <input bind:value={filter} placeholder="Filter playlists" />
    </label>
  {/if}

  <div class="list">
    {#if list.isLoading}
      <div class="state"><Spinner size={16} /></div>
    {:else if filtered.length === 0}
      <p class="state empty">
        {items.length === 0 ? 'You have no playlists yet.' : 'No playlist matches that name.'}
      </p>
    {:else}
      {#each filtered as playlist (playlist.id)}
        <button class="row" onclick={() => add(playlist)} disabled={!!busyId}>
          <span class="art">
            <Cover kind="playlist" id={playlist.id} size={128} alt={playlist.name} radius="8px" />
          </span>
          <span class="meta">
            <span class="name">{playlist.name}</span>
            <span class="count">
              {playlist.track_count}
              {playlist.track_count === 1 ? 'track' : 'tracks'}
            </span>
          </span>
          {#if busyId === playlist.id}
            <Spinner size={14} />
          {:else}
            <Plus size={15} class="add" />
          {/if}
        </button>
      {/each}
    {/if}
  </div>

  <footer>
    <a
      href="/playlists"
      onclick={(event) => {
        event.preventDefault();
        onclose();
        void goto('/playlists');
      }}>Manage playlists</a
    >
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
  .heading {
    min-width: 0;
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
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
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
  .filter {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0 2px 8px;
    padding: 7px 10px;
    border: 1px solid var(--border);
    border-radius: 9px;
    background: var(--surface-2);
    color: var(--text-faint);
  }
  .filter input {
    flex: 1;
    min-width: 0;
    border: 0;
    background: none;
    color: var(--text);
    font: inherit;
    font-size: 12.5px;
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
  .row:disabled {
    cursor: default;
    opacity: 0.75;
  }
  .art {
    width: 38px;
    height: 38px;
    flex: none;
    border-radius: 8px;
    overflow: hidden;
  }
  .meta {
    display: grid;
    min-width: 0;
    flex: 1;
  }
  .name {
    font-size: 13px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .count {
    margin-top: 1px;
    font-size: 11px;
    color: var(--text-faint);
  }
  :global(.add) {
    color: var(--text-faint);
    flex: none;
  }
  .row:hover :global(.add) {
    color: var(--accent);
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
    justify-content: flex-end;
    padding: 8px 4px 2px;
    margin-top: 6px;
    border-top: 1px solid var(--border);
  }
  footer a {
    font-size: 11.5px;
    color: var(--text-faint);
  }
  footer a:hover {
    color: var(--accent);
  }
</style>
