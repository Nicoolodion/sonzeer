<script lang="ts">
  import { useQueryClient } from '@tanstack/svelte-query';
  import { Heart, MoreHorizontal, Pause, Play } from 'lucide-svelte';
  import { toast } from 'svelte-sonner';

  import { library, player as playerApi } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { qk } from '$lib/api/queries';
  import type { Track } from '$lib/api/types';
  import { formatDuration, qualityLabel } from '$lib/audio/format';
  import { addToQueue, playTracks } from '$lib/audio/playback';
  import { player } from '$lib/stores/player.svelte';
  import { profile } from '$lib/stores/profile.svelte';
  import Cover from './Cover.svelte';

  let {
    track,
    index = 0,
    tracks = [track],
    showAlbum = true,
    contextLabel = ''
  }: {
    track: Track;
    index?: number;
    tracks?: Track[];
    showAlbum?: boolean;
    contextLabel?: string;
  } = $props();

  const queryClient = useQueryClient();
  let favorite = $state(false);
  let favoriteFor = '';
  $effect(() => {
    if (favoriteFor !== track.id) {
      favoriteFor = track.id;
      favorite = track.is_favorite;
    }
  });
  let menuOpen = $state(false);
  let menuStyle = $state('');
  let busy = $state(false);

  const isCurrent = $derived(player.item?.track_id === track.id);
  const isPlaying = $derived(isCurrent && player.playing);

  function toggleMenu(event: MouseEvent) {
    if (menuOpen) {
      menuOpen = false;
      return;
    }
    const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
    const width = 184;
    const height = 124;
    const left = Math.max(8, Math.min(window.innerWidth - width - 8, rect.right - width));
    const top =
      rect.bottom + height + 8 > window.innerHeight
        ? Math.max(8, rect.top - height - 6)
        : rect.bottom + 6;
    menuStyle = `left:${left}px; top:${top}px; width:${width}px`;
    menuOpen = true;
  }

  function onRowDoubleClick(event: MouseEvent) {
    if ((event.target as HTMLElement).closest('button')) return;
    void playTracks(tracks, index).catch((error) => toast.error(errorMessage(error)));
  }

  async function togglePlay() {
    if (isCurrent) {
      await playerApi.toggle().catch(() => {});
      return;
    }
    try {
      await playTracks(tracks, index);
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function toggleFavorite() {
    busy = true;
    const next = !favorite;
    favorite = next;
    try {
      if (next) await library.favorite(track.id);
      else await library.unfavorite(track.id);
      const id = profile.profile?.id ?? 'unknown';
      void queryClient.invalidateQueries({ queryKey: qk.favorites(id) });
      void queryClient.invalidateQueries({ queryKey: ['library', id] });
    } catch (error) {
      favorite = !next;
      toast.error(errorMessage(error));
    } finally {
      busy = false;
    }
  }

  async function queue() {
    try {
      await addToQueue(track);
      toast.success('Added to queue');
      menuOpen = false;
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }
</script>

<div
  class="row"
  class:current={isCurrent}
  class:menu-open={menuOpen}
  role="group"
  aria-label={`${track.title} by ${track.artist ?? 'unknown'}`}
  ondblclick={onRowDoubleClick}
>
  <button
    class="index"
    onclick={togglePlay}
    aria-label={isPlaying ? 'Pause' : `Play ${track.title}`}
  >
    {#if isCurrent && player.playing}
      <span class="equalizer"><span></span><span></span><span></span><span></span></span>
    {:else if isCurrent}
      <Pause size={15} />
    {:else}
      <span class="num">{index + 1}</span>
      <Play size={15} class="hover-play" />
    {/if}
  </button>

  <div class="art">
    <Cover kind="track" id={track.id} size={128} alt={track.title} radius="6px" />
  </div>

  <div class="meta">
    <p class="title">{track.title}</p>
    <p class="sub">
      {track.artist ?? 'Unknown artist'}
      {#if showAlbum && track.album}<span class="dot">·</span>{track.album}{/if}
    </p>
  </div>

  <div class="chips">
    {#if !track.entitled}<span class="chip faint">not saved</span>{/if}
    {#if track.best_quality}<span class="chip">{qualityLabel(track.best_quality)}</span>{/if}
    {#if !track.available}<span class="chip warn">fetching</span>{/if}
  </div>

  <span class="duration tabular">{formatDuration(track.duration_ms)}</span>

  <button
    class="heart"
    class:on={favorite}
    onclick={toggleFavorite}
    disabled={busy}
    aria-label={favorite ? 'Remove from favorites' : 'Add to favorites'}
    title={favorite ? 'Remove from favorites' : 'Add to favorites'}
  >
    <Heart size={16} fill={favorite ? 'currentColor' : 'none'} />
  </button>

  <div class="menu-wrap">
    <button class="more" onclick={toggleMenu} aria-label="More actions">
      <MoreHorizontal size={16} />
    </button>
  </div>

  {#if menuOpen}
    <button class="menu-backdrop" aria-label="Close menu" onclick={() => (menuOpen = false)}
    ></button>
    <div class="menu panel" role="menu" style={menuStyle}>
      <button role="menuitem" onclick={queue}>Add to queue</button>
      <button
        role="menuitem"
        onclick={async () => {
          try {
            await playTracks([track], 0);
            menuOpen = false;
          } catch (error) {
            toast.error(errorMessage(error));
          }
        }}>Play now</button
      >
      {#if contextLabel}<p class="menu-label">{contextLabel}</p>{/if}
    </div>
  {/if}
</div>

<style>
  .row {
    display: grid;
    grid-template-columns: 34px 40px minmax(0, 1fr) auto auto 32px 32px;
    gap: 10px;
    align-items: center;
    padding: 6px 10px;
    border-radius: 10px;
    content-visibility: auto;
    contain-intrinsic-size: 52px;
    transition: background var(--motion-fast) var(--ease-out-soft);
  }
  /* Paint containment on an open row would clip its fixed menu. */
  .row.menu-open {
    content-visibility: visible;
    contain: none;
  }
  .row:hover,
  .row.current {
    background: color-mix(in oklab, var(--surface-2) 70%, transparent);
  }
  .index {
    width: 30px;
    height: 30px;
    display: grid;
    place-items: center;
    background: none;
    border: 0;
    color: var(--text-faint);
    cursor: pointer;
    border-radius: 8px;
  }
  .num {
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }
  :global(.hover-play) {
    display: none;
  }
  .index:hover .num {
    display: none;
  }
  .index:hover :global(.hover-play) {
    display: block;
    color: var(--text);
  }
  .art {
    width: 40px;
  }
  .meta {
    min-width: 0;
  }
  .title {
    margin: 0;
    font-size: 13.5px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .current .title {
    color: var(--accent);
  }
  .sub {
    margin: 1px 0 0;
    font-size: 12px;
    color: var(--text-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .dot {
    margin: 0 6px;
    color: var(--text-faint);
  }
  .chips {
    display: flex;
    gap: 5px;
  }
  .chip {
    font-size: 10px;
    letter-spacing: 0.02em;
    padding: 2px 7px;
    border-radius: 999px;
    border: 1px solid var(--border);
    color: var(--text-muted);
  }
  .chip.warn {
    color: var(--warning);
    border-color: color-mix(in oklab, var(--warning) 40%, transparent);
  }
  .chip.faint {
    color: var(--text-faint);
  }
  .duration {
    font-size: 12px;
    color: var(--text-faint);
  }
  .heart,
  .more {
    width: 30px;
    height: 30px;
    display: grid;
    place-items: center;
    background: none;
    border: 0;
    color: var(--text-faint);
    cursor: pointer;
    border-radius: 8px;
  }
  .heart:hover,
  .more:hover {
    color: var(--text);
    background: var(--surface-3);
  }
  .heart.on {
    color: var(--accent);
  }
  .menu-wrap {
    position: relative;
  }
  .menu-backdrop {
    position: fixed;
    inset: 0;
    z-index: 55;
    border: 0;
    padding: 0;
    background: transparent;
    cursor: default;
  }
  .menu {
    position: fixed;
    z-index: 60;
    min-width: 170px;
    border-radius: 12px;
    padding: 6px;
    background: var(--surface-2);
    box-shadow: var(--shadow-2);
    display: grid;
  }
  .menu button {
    text-align: left;
    padding: 8px 10px;
    border: 0;
    background: none;
    border-radius: 8px;
    color: var(--text);
    cursor: pointer;
    font-size: 13px;
  }
  .menu button:hover {
    background: var(--surface-3);
  }
  .menu-label {
    margin: 6px 10px 4px;
    font-size: 10px;
    text-transform: uppercase;
    letter-spacing: 0.12em;
    color: var(--text-faint);
  }
  @media (max-width: 700px) {
    .row {
      grid-template-columns: 28px 36px minmax(0, 1fr) auto 28px;
    }
    .chips,
    .duration,
    .heart {
      display: none;
    }
  }
</style>
