<script lang="ts">
  import { useQueryClient } from '@tanstack/svelte-query';
  import {
    Heart,
    ListMusic,
    Maximize2,
    Pause,
    Play,
    Repeat,
    Repeat1,
    Shuffle,
    SkipBack,
    SkipForward,
    Volume1,
    Volume2,
    VolumeX
  } from 'lucide-svelte';
  import { toast } from 'svelte-sonner';

  import { library, player as playerApi } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { qk } from '$lib/api/queries';
  import { formatDuration, qualityLabel } from '$lib/audio/format';
  import { profile } from '$lib/stores/profile.svelte';
  import { player } from '$lib/stores/player.svelte';
  import { ui } from '$lib/stores/ui.svelte';
  import Cover from '$lib/components/music/Cover.svelte';

  const queryClient = useQueryClient();
  let dragging = $state(false);
  let dragValue = $state(0);
  const volumeValue = $derived(player.volume);
  let favorited = $state(false);

  $effect(() => {
    // Reset the local heart when the track changes; the queue item carries no
    // favorite flag, so the row query is the source of truth.
    void player.item?.track_id;
    favorited = false;
  });

  const position = $derived(dragging ? dragValue : player.position);
  const duration = $derived(player.duration ?? player.item?.duration_ms ?? 0);
  const progress = $derived(duration > 0 ? Math.min(100, (position / duration) * 100) : 0);
  const item = $derived(player.item);

  async function toggle() {
    try {
      await playerApi.toggle();
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function next() {
    await playerApi.next().catch((error) => toast.error(errorMessage(error)));
  }

  async function previous() {
    await playerApi.previous().catch((error) => toast.error(errorMessage(error)));
  }

  function seekStart() {
    dragging = true;
    dragValue = player.position;
  }

  function seekInput(event: Event) {
    dragValue = Number((event.target as HTMLInputElement).value);
  }

  async function seekCommit(event: Event) {
    const value = Number((event.target as HTMLInputElement).value);
    dragging = false;
    await playerApi.seek(value).catch((error) => toast.error(errorMessage(error)));
  }

  async function setVolume(event: Event) {
    const value = Number((event.target as HTMLInputElement).value) / 100;
    await playerApi.setVolume(value).catch(() => {});
  }

  async function toggleMute() {
    const next = volumeValue > 0 ? 0 : 0.8;
    await playerApi.setVolume(next).catch(() => {});
  }

  async function cycleRepeat() {
    const order = ['off', 'all', 'one'] as const;
    const nextMode = order[(order.indexOf(player.repeat) + 1) % order.length];
    await playerApi.setRepeat(nextMode).catch(() => {});
  }

  async function toggleFavorite() {
    if (!item) return;
    favorited = !favorited;
    try {
      if (favorited) await library.favorite(item.track_id);
      else await library.unfavorite(item.track_id);
      const id = profile.profile?.id ?? 'unknown';
      void queryClient.invalidateQueries({ queryKey: qk.favorites(id) });
    } catch (error) {
      favorited = !favorited;
      toast.error(errorMessage(error));
    }
  }

  const VolumeIcon = $derived(volumeValue === 0 ? VolumeX : volumeValue < 0.5 ? Volume1 : Volume2);
</script>

{#if item}
  <div class="player" class:expanded={ui.nowPlayingOpen}>
    <div class="now">
      <button
        class="art"
        onclick={() => (ui.nowPlayingOpen = !ui.nowPlayingOpen)}
        aria-label="Open now playing"
      >
        <Cover kind="track" id={item.track_id} size={128} alt={item.title} radius="8px" />
        {#if ui.nowPlayingOpen}<Maximize2 size={13} class="expand" />{/if}
      </button>
      <div class="meta">
        <p class="title">{item.title}</p>
        <p class="sub">
          {item.artist || 'Unknown artist'}
          {#if item.quality}<span class="quality">{qualityLabel(item.quality)}</span
            >{:else if item.source === 'preview'}<span class="quality">preview</span>{/if}
        </p>
      </div>
      <button
        class="icon heart"
        class:on={favorited}
        onclick={toggleFavorite}
        aria-label="Favorite"
      >
        <Heart size={15} fill={favorited ? 'currentColor' : 'none'} />
      </button>
    </div>

    <div class="transport">
      <div class="buttons">
        <button
          class="icon"
          class:on={player.shuffle}
          onclick={() => playerApi.toggleShuffle()}
          aria-label="Shuffle"
        >
          <Shuffle size={15} />
        </button>
        <button class="icon" onclick={previous} aria-label="Previous"><SkipBack size={17} /></button
        >
        <button class="play" onclick={toggle} aria-label={player.playing ? 'Pause' : 'Play'}>
          {#if player.playing}<Pause size={18} fill="currentColor" />{:else}<Play
              size={18}
              fill="currentColor"
            />{/if}
        </button>
        <button class="icon" onclick={next} aria-label="Next"><SkipForward size={17} /></button>
        <button
          class="icon"
          class:on={player.repeat !== 'off'}
          onclick={cycleRepeat}
          aria-label="Repeat"
        >
          {#if player.repeat === 'one'}<Repeat1 size={15} />{:else}<Repeat size={15} />{/if}
        </button>
      </div>
      <div class="timeline">
        <span class="time tabular">{formatDuration(position)}</span>
        <div class="track">
          <div class="fill" style={`width:${progress}%`}></div>
          <input
            type="range"
            min="0"
            max={duration || 1}
            value={position}
            onpointerdown={seekStart}
            oninput={seekInput}
            onchange={seekCommit}
            aria-label="Seek"
          />
        </div>
        <span class="time tabular">{formatDuration(duration)}</span>
      </div>
    </div>

    <div class="side">
      {#if player.buffering}<span class="buffering">buffering</span>{/if}
      <button
        class="icon"
        class:on={ui.queueOpen}
        onclick={() => (ui.queueOpen = !ui.queueOpen)}
        aria-label="Queue"
      >
        <ListMusic size={16} />
      </button>
      <div class="volume">
        <button class="icon" onclick={toggleMute} aria-label="Mute">
          <VolumeIcon size={16} />
        </button>
        <input
          type="range"
          min="0"
          max="100"
          value={volumeValue * 100}
          oninput={setVolume}
          aria-label="Volume"
        />
      </div>
    </div>
  </div>
{:else}
  <div class="player empty">
    <p>Nothing playing yet. Pick a track to begin.</p>
  </div>
{/if}

<style>
  .player {
    display: grid;
    grid-template-columns: minmax(180px, 1fr) minmax(320px, 2fr) minmax(150px, 1fr);
    align-items: center;
    gap: 16px;
    padding: 10px 18px;
    border-top: 1px solid var(--border);
    background: color-mix(in oklab, var(--surface-1) 88%, transparent);
    backdrop-filter: blur(14px);
  }
  .player.empty {
    grid-template-columns: 1fr;
    justify-items: center;
    color: var(--text-faint);
    font-size: 12px;
    min-height: 64px;
  }
  .now {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }
  .art {
    width: 40px;
    height: 40px;
    padding: 0;
    border: 0;
    background: none;
    cursor: pointer;
    position: relative;
    border-radius: 8px;
  }
  :global(.expand) {
    position: absolute;
    inset: 0;
    margin: auto;
    color: #fff;
    opacity: 0.9;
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
  .quality {
    display: inline-block;
    margin-left: 6px;
    padding: 1px 5px;
    border-radius: 999px;
    border: 1px solid var(--border);
    font-size: 9.5px;
    letter-spacing: 0.03em;
    color: var(--text-faint);
    vertical-align: 1px;
  }
  .transport {
    display: grid;
    gap: 4px;
    justify-items: center;
  }
  .buttons {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .icon {
    width: 30px;
    height: 30px;
    display: grid;
    place-items: center;
    border-radius: 8px;
    border: 0;
    background: none;
    color: var(--text-muted);
    cursor: pointer;
  }
  .icon:hover {
    color: var(--text);
    background: var(--surface-2);
  }
  .icon.on {
    color: var(--accent);
  }
  .play {
    width: 38px;
    height: 38px;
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
  .timeline {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    max-width: 560px;
  }
  .time {
    font-size: 10.5px;
    color: var(--text-faint);
    min-width: 32px;
    text-align: center;
  }
  .track {
    position: relative;
    flex: 1;
    height: 14px;
    display: flex;
    align-items: center;
  }
  .track::before {
    content: '';
    position: absolute;
    left: 0;
    right: 0;
    height: 3px;
    border-radius: 2px;
    background: var(--surface-3);
  }
  .fill {
    position: absolute;
    left: 0;
    height: 3px;
    border-radius: 2px;
    background: var(--accent);
    pointer-events: none;
  }
  .track input {
    appearance: none;
    width: 100%;
    height: 14px;
    background: none;
    margin: 0;
    cursor: pointer;
  }
  .track input::-webkit-slider-thumb {
    appearance: none;
    width: 11px;
    height: 11px;
    border-radius: 50%;
    background: var(--text);
    opacity: 0;
    transition: opacity var(--motion-fast);
  }
  .track:hover input::-webkit-slider-thumb {
    opacity: 1;
  }
  .side {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 6px;
  }
  .volume {
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .volume input {
    width: 76px;
    accent-color: var(--accent);
  }
  .buffering {
    font-size: 10px;
    text-transform: uppercase;
    letter-spacing: 0.1em;
    color: var(--text-faint);
  }
  .heart.on {
    color: var(--accent);
  }
  @media (max-width: 900px) {
    .player {
      grid-template-columns: 1fr auto;
      grid-template-areas: 'now side' 'transport transport';
      padding: 8px 12px;
    }
    .now {
      grid-area: now;
    }
    .transport {
      grid-area: transport;
    }
    .side {
      grid-area: side;
    }
    .volume {
      display: none;
    }
  }
</style>
