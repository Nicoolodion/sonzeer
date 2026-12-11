<script lang="ts">
  import { page } from '$app/state';
  import { useQueryClient } from '@tanstack/svelte-query';
  import { createQuery } from '@tanstack/svelte-query';
  import { onDestroy, untrack } from 'svelte';
  import { Plus, Search, Sparkles } from 'lucide-svelte';
  import { toast } from 'svelte-sonner';

  import { catalog, player as playerApi } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { qk } from '$lib/api/queries';
  import type { Preview, RemoteTrack, Track } from '$lib/api/types';
  import { previewQueueItem, toQueueItem } from '$lib/audio/playback';
  import { profile } from '$lib/stores/profile.svelte';
  import { player } from '$lib/stores/player.svelte';
  import AlbumCard from '$lib/components/music/AlbumCard.svelte';
  import PlaylistPicker from '$lib/components/music/PlaylistPicker.svelte';
  import TrackList from '$lib/components/music/TrackList.svelte';
  import Spinner from '$lib/components/primitives/Spinner.svelte';
  import Cover from '$lib/components/music/Cover.svelte';

  const profileId = $derived(profile.profile?.id ?? '');
  const queryClient = useQueryClient();

  const initialQ = page.url.searchParams.get('q') ?? '';
  let q = $state(initialQ);
  let debounced = $state(initialQ.trim());
  let mode = $state<'library' | 'all'>('all');
  let previews = $state<Record<string, Preview>>({});
  let saved = $state<Record<string, boolean>>({});
  let busy = $state<Record<string, boolean>>({});
  type AnchorRect = { left: number; right: number; top: number; bottom: number };
  let picker = $state<{ anchor: AnchorRect; track: Track } | null>(null);

  // Adopt external navigation (TopBar, history) without writing the value we
  // just derived back into the URL.
  let lastUrlQ = initialQ;
  $effect(() => {
    const urlQ = page.url.searchParams.get('q') ?? '';
    if (urlQ === lastUrlQ) return;
    lastUrlQ = urlQ;
    if (urlQ !== untrack(() => q.trim())) q = urlQ;
    debounced = urlQ.trim();
  });

  $effect(() => {
    const next = q.trim();
    const timer = setTimeout(() => {
      debounced = next;
      const current = page.url.searchParams.get('q') ?? '';
      if (next !== current) {
        const url = new URL(page.url);
        if (next.length >= 2) url.searchParams.set('q', next);
        else url.searchParams.delete('q');
        history.replaceState(history.state, '', url);
      }
    }, 320);
    return () => clearTimeout(timer);
  });

  const enabled = $derived(debounced.trim().length >= 2);

  let destroyed = false;
  let playbackLoop: AbortController | null = null;

  function beginPlayback(): AbortController {
    playbackLoop?.abort();
    const controller = new AbortController();
    playbackLoop = controller;
    return controller;
  }

  function loopActive(controller: AbortController): boolean {
    return !destroyed && !controller.signal.aborted;
  }

  function delay(ms: number, signal: AbortSignal): Promise<void> {
    return new Promise((resolve) => {
      if (signal.aborted) {
        resolve();
        return;
      }
      let timer: ReturnType<typeof setTimeout> | null = null;
      const finish = () => {
        if (timer) clearTimeout(timer);
        signal.removeEventListener('abort', finish);
        resolve();
      };
      timer = setTimeout(finish, ms);
      signal.addEventListener('abort', finish, { once: true });
    });
  }

  onDestroy(() => {
    destroyed = true;
    playbackLoop?.abort();
    playbackLoop = null;
  });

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

  async function startPreview(candidate: RemoteTrack) {
    const key = `${candidate.artist}::${candidate.title}`;
    // Every new playback request invalidates earlier polling loops so a slow
    // preview can never start playing after the user picked something else.
    const controller = beginPlayback();
    const active = player.item;
    // The same preview is already loaded: toggle instead of restarting it.
    if (
      active &&
      active.source === 'preview' &&
      active.title === candidate.title &&
      active.artist === candidate.artist
    ) {
      await playerApi.toggle().catch((error) => toast.error(errorMessage(error)));
      if (playbackLoop === controller) playbackLoop = null;
      return;
    }
    busy = { ...busy, [key]: true };
    try {
      const track = await catalog.resolve(candidate);
      if (!loopActive(controller)) return;
      const preview = await catalog.createPreview(track.id);
      if (!loopActive(controller)) return;
      previews = { ...previews, [track.id]: preview };
      if (preview.status === 'ready') {
        await playerApi.setQueue([previewQueueItem(track, preview)], 0, true);
        if (!loopActive(controller)) return;
        toast.success('Preview ready');
      } else if (preview.status === 'queued') {
        toast.info('Preparing a preview…');
        void watchPreview(track, preview.id, controller);
      } else {
        toast.error(`Preview ${preview.status}`);
      }
    } catch (error) {
      if (loopActive(controller)) toast.error(errorMessage(error));
    } finally {
      busy = { ...busy, [key]: false };
    }
  }

  async function watchPreview(track: Track, previewId: string, controller: AbortController) {
    try {
      for (let attempt = 0; attempt < 90; attempt += 1) {
        await delay(2000, controller.signal);
        if (!loopActive(controller)) return;
        try {
          const preview = await catalog.preview(previewId);
          if (!loopActive(controller)) return;
          previews = { ...previews, [track.id]: preview };
          if (preview.status === 'ready') {
            // Something else may have started playing while the preview was
            // being prepared; never replace it with a stale preview.
            const current = player.item;
            if (current && !(current.source === 'preview' && current.track_id === track.id)) {
              return;
            }
            await playerApi.setQueue([previewQueueItem(track, preview)], 0, true);
            if (!loopActive(controller)) return;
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
    } finally {
      if (playbackLoop === controller) playbackLoop = null;
    }
  }

  async function waitForAvailability(
    trackId: string,
    controller: AbortController,
    timeoutMs = 25_000
  ): Promise<boolean> {
    const started = Date.now();
    while (Date.now() - started < timeoutMs) {
      await delay(1500, controller.signal);
      if (!loopActive(controller)) return false;
      try {
        const detail = await catalog.track(trackId);
        if (!loopActive(controller)) return false;
        if (detail.available) return true;
      } catch {
        // keep waiting; the promotion may still be running
        if (!loopActive(controller)) return false;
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

  async function openAdd(candidate: RemoteTrack, event: MouseEvent) {
    const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
    try {
      const track = await catalog.resolve(candidate);
      picker = {
        anchor: { left: rect.left, right: rect.right, top: rect.top, bottom: rect.bottom },
        track
      };
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function promotePreview(track: Track) {
    const active = player.item;
    if (!active || active.track_id !== track.id || active.source !== 'preview') return;
    const position = player.position;
    const controller = beginPlayback();
    try {
      // The promotion job moves the file; wait until the library variant is
      // ready before switching the stream, otherwise the engine would get a
      // 409 audio_not_ready.
      const ready = track.available || (await waitForAvailability(track.id, controller));
      if (!ready || !loopActive(controller)) return;
      const current = player.item;
      if (!current || current.track_id !== track.id || current.source !== 'preview') return;
      await playerApi.setQueue([toQueueItem(track)], 0, true);
      if (!loopActive(controller)) return;
      await playerApi.seek(position);
    } catch (error) {
      if (loopActive(controller)) toast.error(errorMessage(error));
    } finally {
      if (playbackLoop === controller) playbackLoop = null;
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
    <button class:active={mode === 'all'} onclick={() => (mode = 'all')}
      ><Sparkles size={13} /> All music</button
    >
    <button class:active={mode === 'library'} onclick={() => (mode = 'library')}>Library</button>
  </div>

  {#if !enabled}
    <p class="hint">Type at least two characters.</p>
  {:else if mode === 'library'}
    {#if local.isLoading}
      <div class="loading"><Spinner /></div>
    {:else if local.isError}
      <div class="error-box">
        <p>Could not search your library. {errorMessage(local.error)}</p>
        <button class="chip" onclick={() => local.refetch()}>Try again</button>
      </div>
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
  {:else if remote.isError}
    <div class="error-box">
      <p>Could not reach the music catalog. {errorMessage(remote.error)}</p>
      <button class="chip" onclick={() => remote.refetch()}>Try again</button>
    </div>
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
                  onclick={(event) => openAdd(candidate, event)}
                  ><Plus size={12} /> Add to playlist</button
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

{#if picker}
  <PlaylistPicker
    anchor={picker.anchor}
    trackIds={[picker.track.id]}
    subtitle={`${picker.track.title}${picker.track.artist ? ` · ${picker.track.artist}` : ''}`}
    onclose={() => (picker = null)}
    onadded={() => {
      if (picker) void promotePreview(picker.track);
    }}
  />
{/if}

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
  .error-box {
    border: 1px solid color-mix(in oklab, var(--danger) 35%, transparent);
    background: color-mix(in oklab, var(--danger) 8%, transparent);
    border-radius: 12px;
    padding: 14px 16px;
    margin: 14px 0;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
  }
  .error-box p {
    margin: 0;
    color: var(--text);
    font-size: 13px;
  }
  .hint.small {
    font-size: 11px;
  }
  .loading {
    display: grid;
    place-items: center;
    padding: 40px;
  }
  @media (max-width: 700px) {
    .actions .chip {
      padding: 5px 8px;
      font-size: 10.5px;
    }
  }
</style>
