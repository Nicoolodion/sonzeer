<script lang="ts">
  import { createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { goto } from '$app/navigation';
  import { toast } from 'svelte-sonner';

  import { library as libraryApi } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { queries } from '$lib/api/queries';
  import type { Album, Track } from '$lib/api/types';
  import AlbumCard from '$lib/components/music/AlbumCard.svelte';
  import TrackList from '$lib/components/music/TrackList.svelte';
  import EmptyState from '$lib/components/primitives/EmptyState.svelte';
  import Spinner from '$lib/components/primitives/Spinner.svelte';
  import Cover from '$lib/components/music/Cover.svelte';
  import SpotifyImportDialog from '$lib/components/spotify/SpotifyImportDialog.svelte';
  import { profile } from '$lib/stores/profile.svelte';

  const profileId = $derived(profile.profile?.id ?? '');
  const enabled = $derived(!!profile.profile?.id);
  const queryClient = useQueryClient();
  let importDialog = $state<{ open: () => void } | null>(null);

  let tab = $state<'songs' | 'albums' | 'artists'>('songs');
  let sort = $state<'added_at' | 'title' | 'artist'>('added_at');
  let extra: Track[] = $state([]);
  /** undefined = no extra page requested yet, null = no further pages. */
  let extraCursor = $state<string | null | undefined>(undefined);
  let loadingMore = $state(false);

  const songs = createQuery(() => ({
    ...queries.library(profileId, { limit: 60, sort }),
    enabled: enabled && tab === 'songs'
  }));
  // Albums and artists come from the whole library, not a single clamped page.
  // Page through every cursor only while one of those tabs is open.
  const collection = createQuery(() => ({
    queryKey: ['library', profileId, { collection: 'albums', sort: 'title' }],
    queryFn: async () => {
      const items: Track[] = [];
      let cursor: string | null = null;
      for (let page = 0; page < 500; page += 1) {
        const response = await libraryApi.list({
          limit: 200,
          sort: 'title',
          ...(cursor ? { cursor } : {})
        });
        items.push(...response.items);
        cursor = response.next_cursor ?? null;
        if (!cursor) break;
      }
      return items;
    },
    enabled: enabled && tab !== 'songs'
  }));

  let lastSort = '';
  let lastPageSignature = '';
  let loadMoreToken = 0;
  $effect(() => {
    // Drop appended pages when the sort changes or the first page is
    // refetched with different tracks; otherwise the list could repeat a
    // track (keyed each) or show entries from the wrong sort order.
    const signature = (songs.data?.items ?? []).map((track) => track.id).join(',');
    if (lastSort !== sort || lastPageSignature !== signature) {
      lastSort = sort;
      lastPageSignature = signature;
      extra = [];
      extraCursor = undefined;
      loadingMore = false;
      loadMoreToken += 1;
    }
  });

  const tracks = $derived([...(songs.data?.items ?? []), ...extra]);
  const hasMore = $derived(extraCursor === undefined ? !!songs.data?.next_cursor : !!extraCursor);

  const libraryAlbums = $derived.by(() => {
    const seen = new Map<string, Album>();
    for (const track of collection.data ?? []) {
      if (track.album_id && track.album && !seen.has(track.album_id)) {
        seen.set(track.album_id, {
          id: track.album_id,
          title: track.album,
          artist_id: track.artist_id ?? null,
          artist: track.artist ?? null,
          release_year: track.release_year ?? null,
          release_date: null,
          album_type: 'album',
          cover_url: track.cover_url ?? null,
          track_count: 0
        });
      }
    }
    return [...seen.values()];
  });

  const libraryArtists = $derived.by(() => {
    const seen = new Map<string, { id: string; name: string; count: number }>();
    for (const track of collection.data ?? []) {
      if (!track.artist_id || !track.artist) continue;
      const existing = seen.get(track.artist_id);
      if (existing) existing.count += 1;
      else seen.set(track.artist_id, { id: track.artist_id, name: track.artist, count: 1 });
    }
    return [...seen.values()];
  });

  async function onSpotifyImported(playlistIds: string[]) {
    await queryClient.invalidateQueries({ queryKey: ['library', profileId] });
    await queryClient.invalidateQueries({ queryKey: ['playlists', profileId] });
    if (playlistIds.length === 1) await goto(`/playlists/${playlistIds[0]}`);
    else await goto('/playlists');
  }

  async function loadMore() {
    const cursor = extraCursor === undefined ? (songs.data?.next_cursor ?? null) : extraCursor;
    if (!cursor) return;
    const token = ++loadMoreToken;
    const requestSort = sort;
    loadingMore = true;
    try {
      const page = await libraryApi.list({ limit: 60, sort: requestSort, cursor });
      // A sort change resets the list while this request is in flight; never
      // append a page that belongs to the previous ordering.
      if (token !== loadMoreToken || requestSort !== sort) return;
      extra = [...extra, ...page.items];
      extraCursor = page.next_cursor ?? null;
    } catch (error) {
      if (token === loadMoreToken) toast.error(errorMessage(error));
    } finally {
      if (token === loadMoreToken) loadingMore = false;
    }
  }
</script>

<div class="page">
  <header class="head">
    <div>
      <p class="eyebrow">Your collection</p>
      <h1 class="editorial">Library</h1>
    </div>
    <div class="head-actions">
      <button class="import" onclick={() => importDialog?.open()}>Import from Spotify</button>
      <div class="tabs">
        <button class:active={tab === 'songs'} onclick={() => (tab = 'songs')}>Songs</button>
        <button class:active={tab === 'albums'} onclick={() => (tab = 'albums')}>Albums</button>
        <button class:active={tab === 'artists'} onclick={() => (tab = 'artists')}>Artists</button>
      </div>
    </div>
  </header>

  {#if tab === 'songs'}
    <div class="toolbar">
      <label>
        Sort
        <select bind:value={sort}>
          <option value="added_at">Recently added</option>
          <option value="title">Title</option>
          <option value="artist">Artist</option>
        </select>
      </label>
      <a class="link" href="/favorites">Favorites</a>
    </div>
    {#if songs.isLoading}
      <div class="loading"><Spinner /></div>
    {:else}
      <TrackList
        {tracks}
        emptyTitle="Your library is empty"
        emptyDetail="Save a song or import a playlist to see it here."
      />
      {#if hasMore}
        <div class="more">
          <button onclick={loadMore} disabled={loadingMore}
            >{loadingMore ? 'Loading…' : 'Load more'}</button
          >
        </div>
      {/if}
    {/if}
  {:else if tab === 'albums'}
    {#if collection.isLoading}
      <div class="loading"><Spinner /></div>
    {:else if collection.isError}
      <p class="hint">
        Could not load albums. {errorMessage(collection.error)}
        <button class="more-link" onclick={() => collection.refetch()}>Try again</button>
      </p>
    {:else}
      <div class="grid">
        {#each libraryAlbums as album (album.id)}
          <AlbumCard {album} />
        {:else}
          <EmptyState title="No albums yet" detail="Saved tracks bring their albums with them." />
        {/each}
      </div>
    {/if}
  {:else if collection.isLoading}
    <div class="loading"><Spinner /></div>
  {:else if collection.isError}
    <p class="hint">
      Could not load artists. {errorMessage(collection.error)}
      <button class="more-link" onclick={() => collection.refetch()}>Try again</button>
    </p>
  {:else}
    <div class="artists">
      {#each libraryArtists as artist (artist.id)}
        <a class="artist" href={`/artists/${artist.id}`}>
          <Cover kind="artist" id={artist.id} size={256} alt={artist.name} radius="50%" />
          <span>{artist.name}</span>
          <small>{artist.count} tracks</small>
        </a>
      {:else}
        <EmptyState title="No artists yet" detail="Artists appear as your library fills." />
      {/each}
    </div>
  {/if}
</div>

<SpotifyImportDialog bind:this={importDialog} onimported={onSpotifyImported} />

<style>
  .page {
    max-width: 1100px;
    margin: 0 auto;
    padding-top: 16px;
  }
  .head {
    display: flex;
    justify-content: space-between;
    align-items: end;
    gap: 16px;
    flex-wrap: wrap;
    margin-bottom: 18px;
  }
  .eyebrow {
    margin: 0 0 4px;
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.18em;
    color: var(--accent);
  }
  h1 {
    margin: 0;
    font-size: clamp(32px, 5vw, 46px);
  }
  .head-actions {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }
  .import {
    padding: 7px 14px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--surface-2);
    color: var(--text-muted);
    font: inherit;
    font-size: 12.5px;
    cursor: pointer;
  }
  .import:hover {
    color: var(--accent);
    border-color: var(--border-strong);
  }
  .tabs {
    display: flex;
    gap: 6px;
  }
  .tabs button {
    padding: 7px 14px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: none;
    color: var(--text-muted);
    font-size: 12.5px;
    cursor: pointer;
  }
  .tabs button.active {
    background: var(--accent-soft);
    color: var(--accent);
    border-color: transparent;
  }
  .toolbar {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-bottom: 10px;
    font-size: 12px;
    color: var(--text-muted);
  }
  .toolbar label {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  select {
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 8px;
    color: var(--text);
    padding: 6px 8px;
    font: inherit;
    font-size: 12px;
  }
  .link {
    color: var(--text-muted);
  }
  .link:hover {
    color: var(--accent);
  }
  .hint {
    color: var(--text-faint);
    font-size: 13px;
  }
  .more-link {
    margin-left: 8px;
    border: 0;
    background: none;
    color: var(--accent);
    font: inherit;
    font-size: 13px;
    cursor: pointer;
    text-decoration: underline;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(150px, 1fr));
    gap: 18px;
  }
  .artists {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(130px, 1fr));
    gap: 18px;
  }
  .artist {
    display: grid;
    gap: 6px;
    justify-items: center;
    text-align: center;
    font-size: 13px;
  }
  .artist small {
    color: var(--text-faint);
    font-size: 11px;
  }
  .artist:hover span {
    color: var(--accent);
  }
  .more {
    display: grid;
    place-items: center;
    padding: 22px;
  }
  .more button {
    padding: 9px 20px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text);
    cursor: pointer;
  }
  .loading {
    display: grid;
    place-items: center;
    padding: 48px;
  }
</style>
