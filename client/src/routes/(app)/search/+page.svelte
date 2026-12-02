<script lang="ts">
  import { page } from '$app/state';
  import { useQueryClient } from '@tanstack/svelte-query';
  import { createQuery } from '@tanstack/svelte-query';
  import { onMount } from 'svelte';
  import { Plus, Search, Sparkles } from 'lucide-svelte';
  import { toast } from 'svelte-sonner';

  import { catalog, playlists as playlistsApi, player as playerApi } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { qk, queries } from '$lib/api/queries';
  import type { Preview, RemoteTrack, Track } from '$lib/api/types';
  import { previewQueueItem, toQueueItem } from '$lib/audio/playback';
  import { profile } from '$lib/stores/profile.svelte';
  import { player } from '$lib/stores/player.svelte';
  import AlbumCard from '$lib/components/music/AlbumCard.svelte';
  import TrackList from '$lib/components/music/TrackList.svelte';
  import Spinner from '$lib/components/primitives/Spinner.svelte';
  import Cover from '$lib/components/music/Cover.svelte';

  const profileId = $derived(profile.profile?.id ?? '');
  const queryClient = useQueryClient();

  let q = $state('');
  let mode = $state<'library' | 'all'>('library');

  onMount(() => {
    q = page.url.searchParams.get('q') ?? '';
    debounced = q;
  });
  let debounced = $state('');
  let previews = $state<Record<string, Preview>>({});
  let saved = $state<Record<string, boolean>>({});
  let busy = $state<Record<string, boolean>>({});
  let playlistDialog = $state<HTMLDialogElement | null>(null);
  let pendingTrack = $state<Track | null>(null);
  let selectedPlaylist = $state('');

  $effect(() => {
    const next = q.trim();
    const timer = setTimeout(() => {
      if (next.length >= 2) debounced = next;
      if (next !== (page.url.searchParams.get('q') ?? '') && next.length >= 2) {
        const url = new URL(page.url);
        url.searchParams.set('q', next);
        history.replaceState(history.state, '', url);
      }
    }, 320);
    return () => clearTimeout(timer);
  });

  const enabled = $derived(debounced.trim().length >= 2);

  const local = createQuery(() => ({
    queryKey: qk.search(profileId, debounced),
    queryFn: () => catalog.search(debounced),
    enabled: enabled && mode === 'library'
  }));
  const remote = createQuery(() => ({
    queryKey: qk.searchRemote(profileId, debounced),
    queryFn: () => catalog.searchRemote(debounced),
    enabled: enabled && mode === 'all'
  }));
  const playlistsQuery = createQuery(() => ({
    ...queries.playlists(profileId),
    enabled: !!profileId
  }));

  async function startPreview(candidate: RemoteTrack) {
    const key = `${candidate.artist}::${candidate.title}`;
    const active = player.item;
    // The same preview is already loaded: toggle instead of restarting it.
    if (
      active &&
      active.source === 'preview' &&
      active.title === candidate.title &&
      active.artist === candidate.artist
    ) {
      await playerApi.toggle().catch((error) => toast.error(errorMessage(error)));
      return;
    }
    busy = { ...busy, [key]: true };
    try {
      const track = await catalog.resolve(candidate);
      const preview = await catalog.createPreview(track.id);
      previews = { ...previews, [track.id]: preview };
      if (preview.status === 'ready') {
        await playerApi.setQueue([previewQueueItem(track, preview)], 0, true);
        toast.success('Preview ready');
      } else if (preview.status === 'queued') {
        toast.info('Preparing a preview…');
        void watchPreview(track, preview.id);
      } else {
        toast.error(`Preview ${preview.status}`);
      }
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      busy = { ...busy, [key]: false };
    }
  }

  async function watchPreview(track: Track, previewId: string) {
    for (let attempt = 0; attempt < 90; attempt += 1) {
      await new Promise((resolve) => setTimeout(resolve, 2000));
      try {
        const preview = await catalog.preview(previewId);
        previews = { ...previews, [track.id]: preview };
        if (preview.status === 'ready') {
          await playerApi.setQueue([previewQueueItem(track, preview)], 0, true);
          toast.success('Preview ready');
          return;
        }
        if (preview.status === 'failed' || preview.status === 'expired') {
          toast.error(`Preview ${preview.status}`);
          return;
        }
      } catch {
        return;
      }
    }
  }

  async function waitForAvailability(trackId: string, timeoutMs = 25_000): Promise<boolean> {
    const started = Date.now();
    while (Date.now() - started < timeoutMs) {
      await new Promise((resolve) => setTimeout(resolve, 1500));
      try {
        const detail = await catalog.track(trackId);
        if (detail.available) return true;
      } catch {
        // keep waiting; the promotion may still be running
      }
    }
    return false;
  }

  async function save(candidate: RemoteTrack) {
    const key = `${candidate.artist}::${candidate.title}`;
    busy = { ...busy, [key]: true };
    try {
      const track = await catalog.resolve(candidate);
      await catalog.save(track.id);
      saved = { ...saved, [key]: true };
      toast.success('Saved to your library');
      void queryClient.invalidateQueries({ queryKey: ['library', profileId] });
      void queryClient.invalidateQueries({ queryKey: qk.search(profileId, debounced) });
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      busy = { ...busy, [key]: false };
    }
  }

  async function openAdd(candidate: RemoteTrack) {
    try {
      pendingTrack = await catalog.resolve(candidate);
      playlistDialog?.showModal();
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function addToPlaylist(event: SubmitEvent) {
    event.preventDefault();
    if (!pendingTrack || !selectedPlaylist) return;
    try {
      await playlistsApi.addTracks(selectedPlaylist, [pendingTrack.id]);
      toast.success('Added to playlist');
      playlistDialog?.close();
      void queryClient.invalidateQueries({
        queryKey: ['playlist-tracks', profileId, selectedPlaylist]
      });
      const track = pendingTrack;
      const active = player.item;
      if (active && active.track_id === track.id && active.source === 'preview') {
        const position = player.position;
        // The promotion job moves the file; wait until the library variant is
        // ready before switching the stream, otherwise the engine would get a
        // 409 audio_not_ready.
        const ready = track.available || (await waitForAvailability(track.id));
        if (ready) {
          await playerApi.setQueue([toQueueItem(track)], 0, true);
          await playerApi.seek(position);
        }
      }
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }
</script>

<div class="search-page">
  <form
    class="field"
    onsubmit={(event) => {
      event.preventDefault();
      debounced = q.trim();
    }}
  >
    <Search size={17} />
    <input bind:value={q} placeholder="Search songs, albums, artists" aria-label="Search" />
    {#if enabled && (local.isFetching || remote.isFetching)}<Spinner size={15} />{/if}
  </form>

  <div class="tabs">
    <button class:active={mode === 'library'} onclick={() => (mode = 'library')}>Library</button>
    <button class:active={mode === 'all'} onclick={() => (mode = 'all')}
      ><Sparkles size={13} /> All music</button
    >
  </div>

  {#if !enabled}
    <p class="hint">Type at least two characters.</p>
  {:else if mode === 'library'}
    {#if local.isLoading}
      <div class="loading"><Spinner /></div>
    {:else if local.data}
      {#if local.data.tracks.length === 0 && local.data.albums.length === 0 && local.data.artists.length === 0}
        <p class="hint">No matches in your library. Try “All music”.</p>
      {:else}
        {#if local.data.tracks.length > 0}
          <h3>Songs</h3>
          <TrackList tracks={local.data.tracks} />
        {/if}
        {#if local.data.albums.length > 0}
          <h3>Albums</h3>
          <div class="grid">
            {#each local.data.albums as album (album.id)}<AlbumCard {album} />{/each}
          </div>
        {/if}
        {#if local.data.artists.length > 0}
          <h3>Artists</h3>
          <div class="artists">
            {#each local.data.artists as artist (artist.id)}
              <a href={`/artists/${artist.id}`} class="artist">
                <Cover kind="artist" id={artist.id} size={128} alt={artist.name} radius="50%" />
                <span>{artist.name}</span>
              </a>
            {/each}
          </div>
        {/if}
      {/if}
    {/if}
  {:else if remote.isLoading}
    <div class="loading"><Spinner /></div>
  {:else if remote.data}
    {#if remote.data.items.length === 0}
      <p class="hint">No remote matches.</p>
    {:else}
      <ul class="remote">
        {#each remote.data.items as candidate (candidate.deezer_id ?? `${candidate.artist}-${candidate.title}`)}
          {@const key = `${candidate.artist}::${candidate.title}`}
          <li>
            <div class="cover">
              <Cover
                kind="remote"
                url={candidate.cover}
                size={128}
                alt={candidate.title}
                radius="8px"
              />
            </div>
            <div class="meta">
              <p class="title">{candidate.title}</p>
              <p class="sub">{candidate.artist}{candidate.album ? ` · ${candidate.album}` : ''}</p>
            </div>
            <div class="actions">
              {#if busy[key]}<Spinner size={15} />{:else}
                <button class="chip" onclick={() => startPreview(candidate)}>Play preview</button>
                <button
                  class="chip"
                  disabled={saved[key]}
                  title="Add this track to your library"
                  onclick={() => save(candidate)}
                >
                  {saved[key] ? 'In library' : 'Save to library'}
                </button>
                <button
                  class="chip"
                  title="Add this track to a playlist"
                  onclick={() => openAdd(candidate)}><Plus size={12} /> Add to playlist</button
                >
              {/if}
            </div>
          </li>
        {/each}
      </ul>
      <p class="hint small">
        Remote results are Deezer metadata; they are resolved into your catalog before previewing or
        saving.
      </p>
    {/if}
  {/if}
</div>

<dialog bind:this={playlistDialog} class="dialog panel">
  <form onsubmit={addToPlaylist} class="form">
    <h3>Add to playlist</h3>
    <p class="hint">{pendingTrack?.title}</p>
    <select bind:value={selectedPlaylist} required>
      <option value="" disabled>Choose a playlist</option>
      {#each playlistsQuery.data?.items ?? [] as playlist (playlist.id)}
        <option value={playlist.id}>{playlist.name}</option>
      {/each}
    </select>
    <div class="actions">
      <button type="button" class="ghost" onclick={() => playlistDialog?.close()}>Cancel</button>
      <button type="submit" class="primary" disabled={!selectedPlaylist}>Add</button>
    </div>
  </form>
</dialog>

<style>
  .search-page {
    max-width: 1040px;
    margin: 0 auto;
    padding-top: 18px;
  }
  .field {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 13px 16px;
    border-radius: 14px;
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text-muted);
  }
  .field input {
    flex: 1;
    border: 0;
    background: none;
    color: var(--text);
    font: inherit;
    font-size: 16px;
    outline: none;
  }
  .tabs {
    display: flex;
    gap: 6px;
    margin: 16px 0 10px;
  }
  .tabs button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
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
  h3 {
    margin: 22px 0 10px;
    font-family: var(--font-serif);
    font-weight: 400;
    font-size: 22px;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(140px, 1fr));
    gap: 16px;
  }
  .artists {
    display: flex;
    flex-wrap: wrap;
    gap: 14px;
  }
  .artist {
    width: 108px;
    display: grid;
    gap: 6px;
    justify-items: center;
    text-align: center;
    font-size: 12px;
  }
  .remote {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 4px;
  }
  .remote li {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px;
    border-radius: 10px;
  }
  .remote li:hover {
    background: var(--surface-2);
  }
  .cover {
    width: 44px;
    flex: 0 0 auto;
  }
  .meta {
    flex: 1;
    min-width: 0;
  }
  .title {
    margin: 0;
    font-size: 13.5px;
  }
  .sub {
    margin: 2px 0 0;
    color: var(--text-muted);
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .actions {
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 5px 10px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text-muted);
    font-size: 11.5px;
    cursor: pointer;
  }
  .chip:hover {
    color: var(--accent);
    border-color: var(--border-strong);
  }
  .chip:disabled {
    color: var(--success);
    border-color: color-mix(in oklab, var(--success) 35%, transparent);
    cursor: default;
    opacity: 0.85;
  }
  .hint {
    color: var(--text-faint);
    font-size: 13px;
    margin: 14px 0;
  }
  .hint.small {
    font-size: 11px;
  }
  .loading {
    display: grid;
    place-items: center;
    padding: 40px;
  }
  .dialog {
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    padding: 20px;
    width: min(380px, 92vw);
    color: var(--text);
    box-shadow: var(--shadow-2);
  }
  .dialog::backdrop {
    background: rgb(0 0 0 / 0.55);
    backdrop-filter: blur(4px);
  }
  .form {
    display: grid;
    gap: 12px;
  }
  h3 {
    margin: 0;
    font-family: var(--font-serif);
    font-size: 20px;
  }
  select {
    padding: 10px 12px;
    border-radius: 9px;
    border: 1px solid var(--border);
    background: var(--surface-2);
    color: var(--text);
    font: inherit;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  .primary {
    background: var(--accent);
    color: var(--accent-contrast);
    border: 0;
    padding: 9px 18px;
    border-radius: 999px;
    cursor: pointer;
    font-weight: 600;
  }
  .ghost {
    background: none;
    border: 0;
    color: var(--text-muted);
    cursor: pointer;
  }
  @media (max-width: 700px) {
    .actions .chip {
      padding: 5px 8px;
      font-size: 10.5px;
    }
  }
</style>
