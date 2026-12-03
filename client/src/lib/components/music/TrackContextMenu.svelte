<script lang="ts">
  import { goto } from '$app/navigation';
  import { useQueryClient } from '@tanstack/svelte-query';
  import {
    ArrowLeft,
    Disc3,
    Heart,
    Info,
    ListEnd,
    ListStart,
    Play,
    Plus,
    Trash2,
    User,
    X
  } from 'lucide-svelte';
  import { toast } from 'svelte-sonner';

  import {
    library,
    player as playerApi,
    playlists as playlistsApi,
    catalog
  } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { invalidateFavorite } from '$lib/api/queries';
  import type { Track, TrackDetail } from '$lib/api/types';
  import {
    formatBitDepth,
    formatBitrate,
    formatBytes,
    formatCodec,
    formatDuration,
    formatSampleRate,
    relativeTime
  } from '$lib/audio/format';
  import { addToQueue, playTracks, toQueueItem } from '$lib/audio/playback';
  import { player } from '$lib/stores/player.svelte';
  import { profile } from '$lib/stores/profile.svelte';
  import Cover from './Cover.svelte';
  import PlaylistPicker from './PlaylistPicker.svelte';

  type AnchorRect = { left: number; right: number; top: number; bottom: number };

  let {
    track,
    x,
    y,
    playlistId = null,
    onclose,
    onremoved
  }: {
    track: Track;
    x: number;
    y: number;
    playlistId?: string | null;
    onclose: () => void;
    onremoved?: (trackId: string) => void;
  } = $props();

  const queryClient = useQueryClient();
  const profileId = $derived(profile.profile?.id ?? '');
  const width = 248;
  let mode = $state<'menu' | 'metadata'>('menu');
  // The menu is mounted for one track at a time; there is no prop change to
  // reconcile with while it is open.
  // svelte-ignore state_referenced_locally
  let favorite = $state(track.is_favorite);
  let busy = $state(false);
  let pickerAnchor = $state<AnchorRect | null>(null);
  let detail = $state<TrackDetail | null>(null);
  let detailLoading = $state(false);
  let detailError = $state<string | null>(null);
  const info = $derived(detail ?? track);

  const position = $derived.by(() => {
    if (typeof window === 'undefined') return '';
    const margin = 8;
    const w = Math.min(width, window.innerWidth - margin * 2);
    const maxHeight = Math.min(430, window.innerHeight - margin * 2);
    const left = Math.min(Math.max(margin, x), window.innerWidth - w - margin);
    const top = window.innerHeight - y < maxHeight + margin ? Math.max(margin, y - maxHeight) : y;
    return `left:${left}px; top:${top}px; width:${w}px; max-height:${maxHeight}px`;
  });

  function closeAfter(action: Promise<unknown>, message: string) {
    if (busy) return;
    busy = true;
    void action
      .then(() => {
        toast.success(message);
        onclose();
      })
      .catch((error) => {
        toast.error(errorMessage(error));
        busy = false;
      });
  }

  function playNow() {
    closeAfter(playTracks([track], 0), 'Playing now');
  }

  function playNext() {
    closeAfter(playerApi.playNext(toQueueItem(track)), 'Added to the front of the queue');
  }

  function queueEnd() {
    closeAfter(addToQueue(track), 'Added to the end of the queue');
  }

  async function toggleFavorite() {
    const next = !favorite;
    favorite = next;
    if (player.item?.track_id === track.id) player.setFavorite(track.id, next);
    try {
      if (next) await library.favorite(track.id);
      else await library.unfavorite(track.id);
      invalidateFavorite(queryClient, profile.profile?.id ?? 'unknown');
    } catch (error) {
      favorite = !next;
      if (player.item?.track_id === track.id) player.setFavorite(track.id, !next);
      toast.error(errorMessage(error));
    }
  }

  function openPlaylistPicker() {
    pickerAnchor = { left: x, right: x, top: y, bottom: y };
  }

  async function removeFromPlaylist() {
    if (!playlistId) return;
    const confirmed = confirm(
      `Remove “${track.title}” from this playlist?\n\nIf the playlist is synced, it will also be removed from Spotify.`
    );
    if (!confirmed) return;
    busy = true;
    try {
      await playlistsApi.removeTrack(playlistId, track.id);
      toast.success('Removed from playlist');
      void queryClient.invalidateQueries({
        queryKey: ['playlist-tracks', profileId, playlistId]
      });
      void queryClient.invalidateQueries({ queryKey: ['playlist', profileId, playlistId] });
      void queryClient.invalidateQueries({ queryKey: ['playlists', profileId] });
      onremoved?.(track.id);
      onclose();
    } catch (error) {
      toast.error(errorMessage(error));
      busy = false;
    }
  }

  function go(path: string) {
    onclose();
    void goto(path);
  }

  async function openMetadata() {
    mode = 'metadata';
    if (detail || detailLoading) return;
    detailLoading = true;
    detailError = null;
    try {
      detail = await catalog.track(track.id);
    } catch (error) {
      detailError = errorMessage(error);
    } finally {
      detailLoading = false;
    }
  }
</script>

<svelte:window
  onkeydown={(event) => {
    if (event.key === 'Escape') onclose();
  }}
/>

<button class="backdrop" aria-label="Close menu" onclick={onclose}></button>

<div class="menu panel" role="menu" style={position}>
  {#if mode === 'metadata'}
    <header>
      <button class="icon" onclick={() => (mode = 'menu')} aria-label="Back">
        <ArrowLeft size={15} />
      </button>
      <p class="heading">Metadata</p>
      <button class="icon" onclick={onclose} aria-label="Close"><X size={15} /></button>
    </header>

    <div class="meta-scroll">
      <div class="meta-head">
        <span class="meta-art">
          <Cover kind="track" id={track.id} size={128} alt={track.title} radius="8px" />
        </span>
        <span class="meta-title">
          <span class="name">{track.title}</span>
          <span class="sub">{track.artist ?? 'Unknown artist'}</span>
        </span>
      </div>

      <div class="audio">
        <p class="block-label">Audio</p>
        {#if detailLoading}
          <p class="meta-hint">Reading audio details…</p>
        {:else if detailError}
          <p class="meta-error">{detailError}</p>
        {:else if !detail?.audio.length}
          <p class="meta-hint">No audio file yet. Details appear once it is downloaded.</p>
        {:else}
          <div class="variants">
            {#each detail.audio as variant (variant.id ?? `${variant.codec}-${variant.bit_depth}-${variant.sample_rate}`)}
              <div class="variant">
                <div class="variant-head">
                  <span class="codec">{formatCodec(variant.codec)}</span>
                  {#if variant.size_bytes}
                    <span class="variant-size">{formatBytes(variant.size_bytes)}</span>
                  {/if}
                </div>
                <dl class="specs">
                  <div>
                    <dt>Bit depth</dt>
                    <dd>{formatBitDepth(variant.bit_depth)}</dd>
                  </div>
                  <div>
                    <dt>Sample rate</dt>
                    <dd>{formatSampleRate(variant.sample_rate)}</dd>
                  </div>
                  <div>
                    <dt>Bitrate</dt>
                    <dd>{formatBitrate(variant.bitrate_bps)}</dd>
                  </div>
                  {#if variant.source}
                    <div>
                      <dt>Source</dt>
                      <dd>{variant.source}</dd>
                    </div>
                  {/if}
                  {#if variant.scope}
                    <div>
                      <dt>Scope</dt>
                      <dd>{variant.scope}</dd>
                    </div>
                  {/if}
                </dl>
              </div>
            {/each}
          </div>
        {/if}
      </div>

      <dl class="facts">
        {#if info.album}
          <div>
            <dt>Album</dt>
            <dd>{info.album}</dd>
          </div>
        {/if}
        {#if info.release_year}
          <div>
            <dt>Year</dt>
            <dd>{info.release_year}</dd>
          </div>
        {/if}
        {#if info.track_number}
          <div>
            <dt>Track</dt>
            <dd>{info.track_number}</dd>
          </div>
        {/if}
        <div>
          <dt>Duration</dt>
          <dd>{formatDuration(info.duration_ms)}</dd>
        </div>
        <div>
          <dt>Status</dt>
          <dd>{info.available ? 'Available' : 'Fetching'}</dd>
        </div>
        <div>
          <dt>In library</dt>
          <dd>{info.entitled ? 'Yes' : 'No'}</dd>
        </div>
        <div>
          <dt>Favorite</dt>
          <dd>{favorite ? 'Yes' : 'No'}</dd>
        </div>
        {#if info.isrc}
          <div>
            <dt>ISRC</dt>
            <dd class="mono">{info.isrc}</dd>
          </div>
        {/if}
        {#if info.added_at}
          <div>
            <dt>Added</dt>
            <dd>{relativeTime(info.added_at)}</dd>
          </div>
        {/if}
        <div>
          <dt>Track ID</dt>
          <dd class="mono">{info.id}</dd>
        </div>
      </dl>
    </div>
  {:else}
    <header>
      <div class="heading-wrap">
        <p class="heading">{track.title}</p>
        <p class="heading-sub">{track.artist ?? 'Unknown artist'}</p>
      </div>
      <button class="icon" onclick={onclose} aria-label="Close"><X size={15} /></button>
    </header>

    <div class="items">
      <button role="menuitem" onclick={playNow} disabled={busy}>
        <Play size={15} /> Play now
      </button>
      <button role="menuitem" onclick={playNext} disabled={busy}>
        <ListStart size={15} /> Add to queue (next)
      </button>
      <button role="menuitem" onclick={queueEnd} disabled={busy}>
        <ListEnd size={15} /> Add to end of queue
      </button>
      <button role="menuitem" onclick={openPlaylistPicker} disabled={busy}>
        <Plus size={15} /> Add to playlist…
      </button>
      <button role="menuitem" onclick={toggleFavorite} disabled={busy}>
        <Heart size={15} fill={favorite ? 'currentColor' : 'none'} />
        {favorite ? 'Remove from favorites' : 'Add to favorites'}
      </button>
      <button role="menuitem" onclick={openMetadata}>
        <Info size={15} /> See metadata
      </button>
      {#if track.album_id}
        <button role="menuitem" onclick={() => go(`/albums/${track.album_id}`)}>
          <Disc3 size={15} /> View album
        </button>
      {/if}
      {#if track.artist_id}
        <button role="menuitem" onclick={() => go(`/artists/${track.artist_id}`)}>
          <User size={15} /> View artist
        </button>
      {/if}
      {#if playlistId}
        <div class="separator"></div>
        <button class="danger" role="menuitem" onclick={removeFromPlaylist} disabled={busy}>
          <Trash2 size={15} /> Remove from playlist
        </button>
        <p class="note">Also removes it from Spotify when the playlist is synced.</p>
      {/if}
    </div>
  {/if}
</div>

{#if pickerAnchor}
  <PlaylistPicker
    anchor={pickerAnchor}
    trackIds={[track.id]}
    subtitle={`${track.title}${track.artist ? ` · ${track.artist}` : ''}`}
    onclose={() => {
      pickerAnchor = null;
      onclose();
    }}
  />
{/if}

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 60;
    border: 0;
    padding: 0;
    background: transparent;
    cursor: default;
  }
  .menu {
    position: fixed;
    z-index: 61;
    display: flex;
    flex-direction: column;
    border-radius: 14px;
    padding: 8px;
    background: color-mix(in oklab, var(--surface-1) 95%, transparent);
    border: 1px solid var(--border);
    box-shadow: var(--shadow-2);
    backdrop-filter: blur(18px) saturate(1.1);
    animation: pop var(--motion-fast) var(--ease-out-soft);
  }
  @keyframes pop {
    from {
      opacity: 0;
      transform: scale(0.97);
    }
    to {
      opacity: 1;
      transform: none;
    }
  }
  header {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 4px 8px;
  }
  .heading-wrap {
    min-width: 0;
    flex: 1;
  }
  .heading {
    margin: 0;
    min-width: 0;
    flex: 1;
    font-size: 12.5px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .heading-sub {
    margin: 2px 0 0;
    font-size: 11px;
    color: var(--text-faint);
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
  .items {
    display: grid;
    gap: 1px;
    overflow-y: auto;
    min-height: 0;
  }
  .items button {
    display: flex;
    align-items: center;
    gap: 9px;
    width: 100%;
    padding: 8px 9px;
    border: 0;
    border-radius: 8px;
    background: none;
    color: var(--text);
    text-align: left;
    font-size: 12.5px;
    cursor: pointer;
  }
  .items button:hover:not(:disabled) {
    background: var(--surface-2);
  }
  .items button:disabled {
    opacity: 0.55;
    cursor: default;
  }
  .items button.danger {
    color: var(--danger);
  }
  .items button.danger:hover:not(:disabled) {
    background: color-mix(in oklab, var(--danger) 12%, transparent);
  }
  .separator {
    height: 1px;
    margin: 5px 4px;
    background: var(--border);
  }
  .note {
    margin: 2px 9px 4px;
    font-size: 10.5px;
    line-height: 1.4;
    color: var(--text-faint);
  }
  .meta-scroll {
    overflow-y: auto;
    min-height: 0;
  }
  .meta-head {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 2px 4px 10px;
  }
  .meta-art {
    width: 46px;
    height: 46px;
    border-radius: 8px;
    overflow: hidden;
    flex: none;
  }
  .meta-title {
    display: grid;
    min-width: 0;
  }
  .meta-title .name {
    font-size: 13px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .meta-title .sub {
    margin-top: 2px;
    font-size: 11.5px;
    color: var(--text-faint);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .audio {
    margin: 0 4px 10px;
    padding: 10px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--surface-2);
  }
  .block-label {
    margin: 0 0 8px;
    font-size: 9.5px;
    letter-spacing: 0.12em;
    text-transform: uppercase;
    color: var(--text-faint);
  }
  .variants {
    display: grid;
    gap: 8px;
  }
  .variant {
    padding: 9px 10px;
    border-radius: 8px;
    background: var(--surface-1);
    border: 1px solid var(--border);
  }
  .variant + .variant {
    margin-top: 2px;
  }
  .variant-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 4px;
  }
  .codec {
    font-size: 12px;
    font-weight: 600;
    letter-spacing: 0.04em;
    color: var(--text);
  }
  .variant-size {
    font-size: 10.5px;
    color: var(--text-faint);
  }
  .specs {
    padding: 0;
  }
  .specs div {
    grid-template-columns: 86px minmax(0, 1fr);
    padding: 3px 0;
    font-size: 11px;
  }
  .specs dt {
    color: var(--text-faint);
  }
  .meta-hint,
  .meta-error {
    margin: 0;
    font-size: 11.5px;
    line-height: 1.5;
  }
  .meta-hint {
    color: var(--text-faint);
  }
  .meta-error {
    color: var(--danger);
  }
  .facts {
    padding-bottom: 0;
  }
  dl {
    display: grid;
    gap: 1px;
    margin: 0;
    padding: 0 4px 4px;
  }
  dl div {
    display: grid;
    grid-template-columns: 74px minmax(0, 1fr);
    gap: 8px;
    padding: 5px 0;
    border-top: 1px solid var(--border);
    font-size: 11.5px;
  }
  dt {
    color: var(--text-faint);
  }
  dd {
    margin: 0;
    color: var(--text);
    overflow-wrap: anywhere;
  }
  .mono {
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 10.5px;
  }
</style>
