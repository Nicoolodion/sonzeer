<script lang="ts">
  import { page } from '$app/state';
  import { goto } from '$app/navigation';
  import { createQuery, useQueryClient } from '@tanstack/svelte-query';
  import {
    ArrowDown,
    ArrowUp,
    Check,
    Play,
    Plus,
    RefreshCw,
    Shuffle,
    Trash2,
    X
  } from 'lucide-svelte';
  import { toast } from 'svelte-sonner';

  import { playlists as playlistsApi, spotify } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { qk, queries } from '$lib/api/queries';
  import type { PlaylistTrack } from '$lib/api/types';
  import {
    formatDuration,
    formatLongDuration,
    qualityLabel,
    relativeTime
  } from '$lib/audio/format';
  import { playTracks } from '$lib/audio/playback';
  import { profile } from '$lib/stores/profile.svelte';
  import { startSpotifyLink, watchSpotifyLink } from '$lib/spotify';
  import { savePreferences } from '$lib/app';
  import Cover from '$lib/components/music/Cover.svelte';
  import TrackContextMenu from '$lib/components/music/TrackContextMenu.svelte';
  import TrackPickerPopover from '$lib/components/music/TrackPickerPopover.svelte';
  import Spinner from '$lib/components/primitives/Spinner.svelte';

  const playlistId = $derived(page.params.id ?? '');
  const profileId = $derived(profile.profile?.id ?? '');
  const queryClient = useQueryClient();

  const detail = createQuery(() => ({
    ...queries.playlist(profileId, playlistId),
    enabled: !!playlistId
  }));
  const tracksQuery = createQuery(() => ({
    ...queries.playlistTracks(profileId, playlistId),
    enabled: !!playlistId,
    // A freshly imported Spotify playlist is filled by a background job; poll
    // until its first tracks land instead of showing a stale empty list.
    refetchInterval: (query) => {
      const data = query.state.data;
      if (!data) return false;
      return detail.data?.source === 'spotify' && data.items.length === 0 ? 4000 : false;
    }
  }));
  const spotifyStatus = createQuery(() => ({
    queryKey: ['spotify-status', profileId],
    queryFn: () => spotify.status(),
    enabled: !!profileId
  }));

  let items = $state<PlaylistTrack[]>([]);
  let etag = $state('');
  type AnchorRect = { left: number; right: number; top: number; bottom: number };
  let addAnchor = $state<AnchorRect | null>(null);
  let trackMenu = $state<{ track: PlaylistTrack; x: number; y: number } | null>(null);
  let reordering = $state(false);
  let spotifyFallbackLink = $state<string | null>(null);
  let cancelSpotifyWatch: (() => void) | null = null;

  $effect(() => {
    if (tracksQuery.data) {
      items = tracksQuery.data.items;
      etag = tracksQuery.data.etag;
    }
  });

  const totalMs = $derived(items.reduce((sum, track) => sum + (track.duration_ms ?? 0), 0));
  const ready = $derived(detail.data?.ready_count ?? 0);
  const count = $derived(detail.data?.track_count ?? items.length);
  const progress = $derived(count > 0 ? (ready / count) * 100 : 0);

  async function playAll(startIndex = 0) {
    if (items.length === 0) return;
    await playTracks(items, startIndex).catch((error) => toast.error(errorMessage(error)));
  }

  async function playShuffled() {
    if (items.length === 0) return;
    const shuffled = [...items];
    for (let i = shuffled.length - 1; i > 0; i -= 1) {
      const j = Math.floor(Math.random() * (i + 1));
      [shuffled[i], shuffled[j]] = [shuffled[j], shuffled[i]];
    }
    await playTracks(shuffled, 0).catch((error) => toast.error(errorMessage(error)));
    void savePreferences({
      playlist_shuffle: { ...(await preferencesSnapshot()), [playlistId]: true }
    });
  }

  async function preferencesSnapshot(): Promise<Record<string, boolean>> {
    try {
      const { core } = await import('$lib/api/client');
      const prefs = await core.prefs();
      return prefs.playlist_shuffle ?? {};
    } catch {
      return {};
    }
  }

  async function reorder(from: number, to: number) {
    if (to < 0 || to >= items.length || reordering) return;
    const next = [...items];
    const [moved] = next.splice(from, 1);
    next.splice(to, 0, moved);
    const previous = items;
    items = next;
    reordering = true;
    try {
      const result = await playlistsApi.reorder(
        playlistId,
        etag,
        next.map((track) => track.id)
      );
      etag = result.etag ?? etag;
    } catch (error) {
      items = previous;
      toast.error(errorMessage(error));
      void queryClient.invalidateQueries({ queryKey: qk.playlistTracks(profileId, playlistId) });
    } finally {
      reordering = false;
    }
  }

  async function remove(trackId: string) {
    try {
      await playlistsApi.removeTrack(playlistId, trackId);
      items = items.filter((track) => track.id !== trackId);
      void queryClient.invalidateQueries({ queryKey: qk.playlist(profileId, playlistId) });
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  function openTrackMenu(event: MouseEvent, track: PlaylistTrack) {
    event.preventDefault();
    trackMenu = { track, x: event.clientX, y: event.clientY };
  }

  function onContextRemoved(trackId: string) {
    items = items.filter((track) => track.id !== trackId);
    void queryClient.invalidateQueries({ queryKey: qk.playlist(profileId, playlistId) });
  }

  async function removePlaylist() {
    const playlist = detail.data;
    if (!playlist) return;
    const confirmed = confirm(
      `Remove “${playlist.name}” from Sonzeer?\n\nThis only deletes it here. The playlist stays untouched on Spotify.`
    );
    if (!confirmed) return;
    try {
      await playlistsApi.remove(playlistId);
      toast.success('Playlist removed from Sonzeer');
      queryClient.removeQueries({ queryKey: qk.playlist(profileId, playlistId) });
      queryClient.removeQueries({ queryKey: qk.playlistTracks(profileId, playlistId) });
      await queryClient.invalidateQueries({ queryKey: qk.playlists(profileId) });
      await goto('/playlists');
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function fetchMissing() {
    try {
      const result = await playlistsApi.fetch(playlistId);
      const missing = result.missing;
      if (result.syncing) {
        toast.info(
          missing > 0
            ? `Checking Spotify for new tracks and fetching ${missing} missing ${missing === 1 ? 'song' : 'songs'}`
            : 'Checking Spotify for new tracks…'
        );
      } else if (missing === 0) {
        toast.info('Every track here is already available');
      } else {
        toast.success(`Queued ${missing} fetch ${missing === 1 ? 'job' : 'jobs'}`);
      }
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function recheck() {
    try {
      const result = await playlistsApi.recheckLossless(playlistId);
      const count = result.jobs.length;
      if (count === 0) toast.info('Every available track is already lossless');
      else toast.success(`Queued ${count} lossless recheck${count === 1 ? '' : 's'}`);
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  function openAdd(event: MouseEvent) {
    const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
    addAnchor = { left: rect.left, right: rect.right, top: rect.top, bottom: rect.bottom };
  }

  function onTracksAdded() {
    void queryClient.invalidateQueries({ queryKey: qk.playlistTracks(profileId, playlistId) });
    void queryClient.invalidateQueries({ queryKey: qk.playlist(profileId, playlistId) });
    void queryClient.invalidateQueries({ queryKey: qk.playlists(profileId) });
  }

  async function connectSpotify() {
    try {
      const authorize = await startSpotifyLink();
      spotifyFallbackLink = authorize.opened ? null : authorize.authorize_url;
      if (authorize.opened) {
        toast.info('Finish linking in your browser. Sonzeer is watching for it.');
      }
      cancelSpotifyWatch?.();
      cancelSpotifyWatch = watchSpotifyLink(
        authorize.expires_in,
        () => {
          void spotifyStatus.refetch();
          spotifyFallbackLink = null;
          toast.success('Spotify connected');
        },
        () => toast.error('Spotify linking timed out')
      );
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function copySpotifyLink() {
    if (!spotifyFallbackLink) return;
    await navigator.clipboard.writeText(spotifyFallbackLink).catch(() => {});
    toast.success('Link copied');
  }
</script>

{#if detail.isLoading}
  <div class="loading"><Spinner /></div>
{:else if detail.data}
  <div class="playlist">
    <header class="hero">
      <div class="hero-art">
        <Cover
          kind="playlist"
          id={playlistId}
          size={512}
          alt={detail.data.name}
          radius="var(--radius-lg)"
        />
      </div>
      <div class="hero-meta">
        <p class="eyebrow">Playlist · {detail.data.source}</p>
        <h1 class="editorial">{detail.data.name}</h1>
        {#if detail.data.description}<p class="desc">{detail.data.description}</p>{/if}
        <p class="counts">
          {count} tracks · {formatLongDuration(totalMs)}
          {#if detail.data.last_synced_at}· synced {relativeTime(detail.data.last_synced_at)}{/if}
        </p>
        <div class="progress" title={`${ready} of ${count} ready`}>
          <span style={`width:${progress}%`}></span>
        </div>
        <p class="ready">{ready} / {count} ready to play</p>

        <div class="controls">
          <button class="primary" onclick={() => playAll(0)}
            ><Play size={16} fill="currentColor" /> Play</button
          >
          <button class="ghost" onclick={playShuffled}><Shuffle size={15} /> Shuffle</button>
          <button class="ghost" onclick={openAdd}><Plus size={15} /> Add tracks</button>
          <button class="ghost" onclick={fetchMissing}
            ><RefreshCw size={15} />
            {detail.data.source === 'spotify' && detail.data.sync_enabled
              ? 'Sync & fetch missing'
              : 'Fetch missing'}</button
          >
          <button class="ghost" onclick={recheck}>Recheck lossless</button>
          <button
            class="ghost danger"
            onclick={removePlaylist}
            title="Remove from Sonzeer (Spotify is not touched)"><Trash2 size={15} /> Remove</button
          >
        </div>

        <div class="spotify">
          {#if spotifyStatus.data?.linked}
            <span class="pill on"><Check size={12} /> Spotify linked</span>
            <a class="link" href="/settings/spotify">Manage sync</a>
          {:else}
            <button class="link" onclick={connectSpotify}>Link Spotify</button>
            {#if spotifyFallbackLink}
              <button class="link" onclick={copySpotifyLink}>Copy Spotify link</button>
            {/if}
          {/if}
        </div>
      </div>
    </header>

    {#if items.length === 0}
      <div class="empty">
        <p>This playlist is empty.</p>
        <button class="primary" onclick={openAdd}><Plus size={15} /> Add tracks</button>
      </div>
    {:else}
      <ol class="tracks">
        {#each items as track, index (track.id)}
          <li
            class:removed={track.removed_on_spotify_at}
            oncontextmenu={(event) => openTrackMenu(event, track)}
          >
            <button class="index" onclick={() => playAll(index)} aria-label={`Play ${track.title}`}>
              <span class="num">{index + 1}</span>
              <Play size={14} class="hover" />
            </button>
            <div class="art">
              <Cover kind="track" id={track.id} size={128} alt={track.title} radius="6px" />
            </div>
            <div class="meta">
              <p class="title">{track.title}</p>
              <p class="sub">{track.artist ?? 'Unknown artist'}</p>
            </div>
            <div class="tags">
              {#if track.best_quality}
                <span class="flag quality" title="Best available quality"
                  >{qualityLabel(track.best_quality)}</span
                >
              {/if}
              {#if track.removed_on_spotify_at}
                <span class="flag">removed on Spotify</span>
              {/if}
              {#if !track.available}<span class="flag warn">fetching</span>{/if}
            </div>
            <span class="duration tabular">{formatDuration(track.duration_ms)}</span>
            <div class="row-actions">
              <button
                onclick={() => reorder(index, index - 1)}
                disabled={index === 0}
                aria-label="Move up"><ArrowUp size={13} /></button
              >
              <button
                onclick={() => reorder(index, index + 1)}
                disabled={index === items.length - 1}
                aria-label="Move down"><ArrowDown size={13} /></button
              >
              <button onclick={() => remove(track.id)} aria-label="Remove"><X size={13} /></button>
            </div>
          </li>
        {/each}
      </ol>
    {/if}
  </div>
{/if}

{#if trackMenu}
  <TrackContextMenu
    track={trackMenu.track}
    x={trackMenu.x}
    y={trackMenu.y}
    {playlistId}
    onclose={() => (trackMenu = null)}
    onremoved={onContextRemoved}
  />
{/if}

{#if addAnchor}
  <TrackPickerPopover
    anchor={addAnchor}
    {playlistId}
    existingIds={items.map((track) => track.id)}
    onclose={() => (addAnchor = null)}
    onsaved={onTracksAdded}
  />
{/if}

<style>
  .playlist {
    max-width: 1000px;
    margin: 0 auto;
    padding-top: 18px;
  }
  .loading {
    display: grid;
    place-items: center;
    padding: 60px;
  }
  .hero {
    display: grid;
    grid-template-columns: 220px minmax(0, 1fr);
    gap: 26px;
    align-items: end;
  }
  .hero-art {
    box-shadow: var(--shadow-2);
  }
  .eyebrow {
    margin: 0 0 6px;
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.18em;
    color: var(--accent);
  }
  h1 {
    margin: 0;
    font-size: clamp(34px, 6vw, 58px);
    line-height: 1;
  }
  .desc {
    margin: 10px 0 0;
    color: var(--text-muted);
    font-size: 13.5px;
    max-width: 56ch;
  }
  .counts {
    margin: 10px 0 0;
    color: var(--text-faint);
    font-size: 12px;
  }
  .progress {
    height: 3px;
    border-radius: 2px;
    background: var(--surface-3);
    margin-top: 12px;
    overflow: hidden;
  }
  .progress span {
    display: block;
    height: 100%;
    background: var(--accent);
  }
  .ready {
    margin: 5px 0 0;
    font-size: 11px;
    color: var(--text-faint);
  }
  .controls {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 18px;
  }
  .primary {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    background: var(--accent);
    color: var(--accent-contrast);
    border: 0;
    padding: 10px 20px;
    border-radius: 999px;
    cursor: pointer;
    font-weight: 600;
    font-size: 13px;
  }
  .ghost {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    background: var(--surface-1);
    color: var(--text-muted);
    border: 1px solid var(--border);
    padding: 9px 14px;
    border-radius: 999px;
    cursor: pointer;
    font-size: 12px;
  }
  .ghost:hover {
    color: var(--text);
    border-color: var(--border-strong);
  }
  .ghost.danger:hover {
    color: var(--danger);
    border-color: color-mix(in oklab, var(--danger) 45%, var(--border));
  }
  .spotify {
    margin-top: 14px;
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: 12px;
  }
  .pill {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 3px 9px;
    border-radius: 999px;
    border: 1px solid var(--border);
    color: var(--text-muted);
    font-size: 11px;
  }
  .pill.on {
    color: var(--success);
    border-color: color-mix(in oklab, var(--success) 40%, transparent);
  }
  .link {
    background: none;
    border: 0;
    color: var(--accent);
    cursor: pointer;
    font-size: 12px;
    padding: 0;
  }
  .tracks {
    list-style: none;
    margin: 26px 0 0;
    padding: 0;
    display: grid;
    gap: 1px;
  }
  .tracks li {
    display: grid;
    grid-template-columns: 30px 38px minmax(0, 1fr) auto auto auto;
    gap: 10px;
    align-items: center;
    padding: 6px 8px;
    border-radius: 8px;
  }
  .tracks li:hover {
    background: var(--surface-2);
  }
  .tracks li.removed .title {
    opacity: 0.6;
    text-decoration: line-through;
  }
  .index {
    background: none;
    border: 0;
    color: var(--text-faint);
    cursor: pointer;
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
  }
  .index :global(.hover) {
    display: none;
  }
  .index:hover .num {
    display: none;
  }
  .index:hover :global(.hover) {
    display: block;
    color: var(--text);
  }
  .art {
    width: 38px;
  }
  .meta {
    min-width: 0;
  }
  .title {
    margin: 0;
    font-size: 13px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .sub {
    margin: 1px 0 0;
    font-size: 11.5px;
    color: var(--text-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .duration {
    font-size: 11px;
    color: var(--text-faint);
  }
  .tags {
    display: flex;
    align-items: center;
    gap: 5px;
  }
  .flag {
    font-size: 10px;
    padding: 2px 7px;
    border-radius: 999px;
    border: 1px solid var(--border);
    color: var(--text-faint);
    white-space: nowrap;
  }
  .flag.quality {
    color: var(--accent);
    border-color: color-mix(in oklab, var(--accent) 35%, var(--border));
    background: var(--accent-soft);
  }
  .flag.warn {
    color: var(--warning);
  }
  .row-actions {
    display: flex;
    gap: 1px;
    opacity: 0;
  }
  .tracks li:hover .row-actions {
    opacity: 1;
  }
  .row-actions button {
    width: 24px;
    height: 24px;
    display: grid;
    place-items: center;
    background: none;
    border: 0;
    color: var(--text-faint);
    cursor: pointer;
    border-radius: 5px;
  }
  .row-actions button:hover {
    background: var(--surface-3);
    color: var(--text);
  }
  .row-actions button:disabled {
    opacity: 0.3;
    cursor: default;
  }
  .empty {
    margin-top: 30px;
    display: grid;
    justify-items: center;
    gap: 10px;
    color: var(--text-muted);
    padding: 40px;
    border: 1px dashed var(--border);
    border-radius: var(--radius-lg);
  }
  @media (max-width: 760px) {
    .hero {
      grid-template-columns: 1fr;
    }
    .hero-art {
      width: 180px;
    }
    .row-actions {
      opacity: 1;
    }
  }
</style>
