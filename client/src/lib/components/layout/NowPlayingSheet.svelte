<script lang="ts">
  import { useQueryClient } from '@tanstack/svelte-query';
  import {
    ChevronDown,
    Heart,
    ListMusic,
    Mic2,
    Pause,
    Play,
    Repeat,
    Repeat1,
    Shuffle,
    SkipBack,
    SkipForward
  } from 'lucide-svelte';
  import { toast } from 'svelte-sonner';

  import { library, player as playerApi } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { invalidateFavorite } from '$lib/api/queries';
  import { formatDuration, qualityLabel } from '$lib/audio/format';
  import { player } from '$lib/stores/player.svelte';
  import { profile } from '$lib/stores/profile.svelte';
  import { ui } from '$lib/stores/ui.svelte';
  import Cover from '$lib/components/music/Cover.svelte';
  import LyricsView from '$lib/components/layout/LyricsView.svelte';

  const queryClient = useQueryClient();
  let dragging = $state(false);
  let dragValue = $state(0);

  const favorited = $derived(player.item?.is_favorite ?? false);
  const position = $derived(dragging ? dragValue : player.position);
  const duration = $derived(player.duration ?? player.item?.duration_ms ?? 0);
  const progress = $derived(duration > 0 ? (position / duration) * 100 : 0);
  const lyricsMode = $derived(ui.mobile && ui.lyricsOpen);

  async function toggle() {
    await playerApi.toggle().catch((error) => toast.error(errorMessage(error)));
  }

  async function next() {
    await playerApi.next().catch((error) => toast.error(errorMessage(error)));
  }

  async function previous() {
    await playerApi.previous().catch((error) => toast.error(errorMessage(error)));
  }

  async function toggleShuffle() {
    await playerApi.toggleShuffle().catch((error) => toast.error(errorMessage(error)));
  }

  async function toggleFavorite() {
    const item = player.item;
    if (!item) return;
    const next = !favorited;
    player.setFavorite(item.track_id, next);
    try {
      if (next) await library.favorite(item.track_id);
      else await library.unfavorite(item.track_id);
      invalidateFavorite(queryClient, profile.profile?.id ?? 'unknown');
    } catch (error) {
      player.setFavorite(item.track_id, !next);
      toast.error(errorMessage(error));
    }
  }

  async function seek(event: Event) {
    const value = Number((event.target as HTMLInputElement).value);
    dragging = false;
    await playerApi.seek(value).catch(() => {});
  }

  async function cycleRepeat() {
    const order = ['off', 'all', 'one'] as const;
    await playerApi
      .setRepeat(order[(order.indexOf(player.repeat) + 1) % 3])
      .catch((error) => toast.error(errorMessage(error)));
  }

  function closeSheet() {
    ui.nowPlayingOpen = false;
    if (ui.mobile) ui.lyricsOpen = false;
  }

  function toggleLyrics() {
    const next = !ui.lyricsOpen;
    ui.lyricsOpen = next;
    ui.queueOpen = false;
    if (next && !ui.mobile) ui.nowPlayingOpen = false;
  }

  function toggleQueue() {
    const next = !ui.queueOpen;
    ui.queueOpen = next;
    if (next) {
      ui.lyricsOpen = false;
      ui.nowPlayingOpen = false;
    }
  }
</script>

{#if ui.nowPlayingOpen && player.item}
  <div
    class="sheet"
    class:lyrics-mode={lyricsMode}
    role="dialog"
    aria-modal="true"
    aria-label="Now playing"
  >
    <div class="ambient" aria-hidden="true"></div>
    <header>
      <button class="icon" onclick={closeSheet} aria-label="Close"><ChevronDown size={22} /></button
      >
      <p class="label">Now playing</p>
      <div class="head-actions">
        <button
          class="icon"
          class:on={ui.queueOpen}
          onclick={toggleQueue}
          aria-label="Queue"
          aria-pressed={ui.queueOpen}
        >
          <ListMusic size={19} />
        </button>
        <button
          class="icon heart"
          class:on={favorited}
          onclick={toggleFavorite}
          aria-label="Favorite"
        >
          <Heart size={19} fill={favorited ? 'currentColor' : 'none'} />
        </button>
      </div>
    </header>

    {#if lyricsMode}
      <div class="compact">
        <div class="compact-art">
          <Cover
            kind="track"
            id={player.item.track_id}
            size={128}
            alt={player.item.title}
            radius="8px"
          />
        </div>
        <div class="compact-meta">
          <p class="compact-title">{player.item.title}</p>
          <p class="compact-artist">{player.item.artist || 'Unknown artist'}</p>
        </div>
        <span class="compact-duration tabular">{formatDuration(duration)}</span>
      </div>
      <div class="lyrics-inline">
        <LyricsView variant="inline" onclose={closeSheet} />
      </div>
    {:else}
      <div class="art">
        <Cover
          kind="track"
          id={player.item.track_id}
          size={1024}
          alt={player.item.title}
          radius="var(--radius-lg)"
        />
      </div>

      <div class="meta">
        <h2 class="editorial">{player.item.title}</h2>
        <p>{player.item.artist || 'Unknown artist'}</p>
        {#if player.item.album}<p class="album">{player.item.album}</p>{/if}
        {#if player.item.quality}
          <p class="quality">{qualityLabel(player.item.quality)}</p>
        {:else if player.item.source === 'preview'}
          <p class="quality">Preview</p>
        {/if}
      </div>

      <div class="timeline">
        <div class="track">
          <div class="fill" style={`width:${progress}%`}></div>
          <input
            type="range"
            min="0"
            max={duration || 1}
            value={position}
            onpointerdown={() => {
              dragging = true;
              dragValue = player.position;
            }}
            oninput={(event) => (dragValue = Number((event.target as HTMLInputElement).value))}
            onchange={seek}
            aria-label="Seek"
          />
        </div>
        <div class="times">
          <span class="tabular">{formatDuration(position)}</span>
          <span class="tabular">{formatDuration(duration)}</span>
        </div>
      </div>
    {/if}

    <div class="controls">
      <button class="icon" class:on={player.shuffle} onclick={toggleShuffle} aria-label="Shuffle">
        <Shuffle size={18} />
      </button>
      <button class="icon big" onclick={previous} aria-label="Previous"
        ><SkipBack size={24} /></button
      >
      <button class="play" onclick={toggle} aria-label={player.playing ? 'Pause' : 'Play'}>
        {#if player.playing}<Pause size={26} fill="currentColor" />{:else}<Play
            size={26}
            fill="currentColor"
          />{/if}
      </button>
      <button class="icon big" onclick={next} aria-label="Next"><SkipForward size={24} /></button>
      <button
        class="icon"
        class:on={player.repeat !== 'off'}
        onclick={cycleRepeat}
        aria-label="Repeat"
      >
        {#if player.repeat === 'one'}<Repeat1 size={18} />{:else}<Repeat size={18} />{/if}
      </button>
      <button
        class="icon"
        class:on={ui.lyricsOpen}
        onclick={toggleLyrics}
        aria-label="Lyrics"
        aria-pressed={ui.lyricsOpen}
      >
        <Mic2 size={18} />
      </button>
    </div>
  </div>
{/if}

<style>
  .sheet {
    position: fixed;
    inset: 0;
    z-index: 60;
    display: flex;
    flex-direction: column;
    padding-top: calc(10px + env(safe-area-inset-top));
    padding-bottom: calc(18px + env(safe-area-inset-bottom));
    padding-left: max(clamp(18px, 5vw, 40px), env(safe-area-inset-left));
    padding-right: max(clamp(18px, 5vw, 40px), env(safe-area-inset-right));
    background: var(--bg);
    overflow-y: auto;
  }
  .sheet.lyrics-mode {
    overflow: hidden;
  }
  .ambient {
    position: absolute;
    inset: 0;
    background:
      radial-gradient(
        60% 45% at 50% 0%,
        color-mix(in oklab, var(--accent) 26%, transparent),
        transparent 70%
      ),
      radial-gradient(
        50% 40% at 20% 90%,
        color-mix(in oklab, var(--accent-strong) 12%, transparent),
        transparent 70%
      );
    pointer-events: none;
    z-index: -1;
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex: none;
  }
  .label {
    margin: 0;
    font-size: 10px;
    text-transform: uppercase;
    letter-spacing: 0.2em;
    color: var(--text-muted);
  }
  .head-actions {
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .icon {
    width: 44px;
    height: 44px;
    display: grid;
    place-items: center;
    border-radius: 50%;
    border: 0;
    background: none;
    color: var(--text-muted);
    cursor: pointer;
  }
  .icon:hover {
    background: var(--surface-2);
    color: var(--text);
  }
  .icon.on {
    color: var(--accent);
  }
  .art {
    width: min(420px, 72vw);
    margin: clamp(16px, 5vh, 48px) auto 0;
    box-shadow: var(--shadow-2);
  }
  .meta {
    text-align: center;
    margin-top: 24px;
  }
  .meta h2 {
    margin: 0;
    font-size: clamp(26px, 5vw, 38px);
    line-height: 1.1;
  }
  .meta p {
    margin: 6px 0 0;
    color: var(--text-muted);
  }
  .meta .album {
    font-size: 12px;
    color: var(--text-faint);
  }
  .meta .quality {
    display: inline-block;
    margin-top: 8px;
    padding: 2px 9px;
    border-radius: 999px;
    border: 1px solid var(--border);
    font-size: 10.5px;
    letter-spacing: 0.04em;
    color: var(--text-faint);
  }
  .timeline {
    width: min(560px, 100%);
    margin: 24px auto 0;
  }
  .track {
    position: relative;
    height: 18px;
    display: flex;
    align-items: center;
  }
  .track::before {
    content: '';
    position: absolute;
    inset-inline: 0;
    height: 4px;
    border-radius: 3px;
    background: var(--surface-3);
  }
  .fill {
    position: absolute;
    height: 4px;
    border-radius: 3px;
    background: var(--accent);
    pointer-events: none;
  }
  .track input {
    appearance: none;
    width: 100%;
    height: 18px;
    background: none;
    margin: 0;
  }
  .track input::-webkit-slider-thumb {
    appearance: none;
    width: 14px;
    height: 14px;
    border-radius: 50%;
    background: var(--text);
  }
  .times {
    display: flex;
    justify-content: space-between;
    font-size: 11px;
    color: var(--text-faint);
  }
  .controls {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: clamp(4px, 2vw, 22px);
    margin-top: 18px;
    flex: none;
  }
  .play {
    width: 64px;
    height: 64px;
    border-radius: 50%;
    border: 0;
    display: grid;
    place-items: center;
    background: var(--accent);
    color: var(--accent-contrast);
    cursor: pointer;
  }
  .play:hover {
    background: var(--accent-strong);
  }
  .compact {
    display: flex;
    align-items: center;
    gap: 12px;
    flex: none;
    margin-top: clamp(12px, 3vh, 24px);
  }
  .compact-art {
    width: 58px;
    flex: none;
  }
  .compact-meta {
    flex: 1;
    min-width: 0;
  }
  .compact-title {
    margin: 0;
    font-size: 16px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .compact-artist {
    margin: 2px 0 0;
    font-size: 13px;
    color: var(--text-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .compact-duration {
    flex: none;
    font-size: 12px;
    color: var(--text-faint);
  }
  .lyrics-inline {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    margin-top: 12px;
  }
  .lyrics-mode .controls {
    margin-top: 10px;
    padding-top: 10px;
    border-top: 1px solid var(--border);
  }
  @media (max-width: 900px) {
    .art {
      width: min(360px, 68vw);
    }
  }
  @media (max-width: 360px) {
    .controls {
      gap: 0;
    }
    .controls .icon {
      width: 38px;
    }
    .play {
      width: 58px;
      height: 58px;
    }
  }
</style>
