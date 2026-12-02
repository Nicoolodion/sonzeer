<script lang="ts">
  import { page } from '$app/state';
  import { createQuery } from '@tanstack/svelte-query';
  import { Play, Shuffle } from 'lucide-svelte';
  import { toast } from 'svelte-sonner';

  import { catalog } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { queries } from '$lib/api/queries';
  import type { Track } from '$lib/api/types';
  import { formatLongDuration } from '$lib/audio/format';
  import { playTracks } from '$lib/audio/playback';
  import { profile } from '$lib/stores/profile.svelte';
  import Cover from '$lib/components/music/Cover.svelte';
  import TrackList from '$lib/components/music/TrackList.svelte';
  import Spinner from '$lib/components/primitives/Spinner.svelte';

  const PAGE_SIZE = 60;
  const albumId = $derived(page.params.id ?? '');
  const profileId = $derived(profile.profile?.id ?? '');
  const album = createQuery(() => ({ ...queries.album(profileId, albumId), enabled: !!albumId }));
  const tracks = createQuery(() => ({
    ...queries.albumTracks(profileId, albumId, { limit: PAGE_SIZE }),
    enabled: !!albumId
  }));

  let extra: Track[] = $state([]);
  /** undefined = no extra page requested yet, null = no further pages. */
  let extraCursor = $state<string | null | undefined>(undefined);
  let loadingMore = $state(false);
  let lastPageSignature = '';

  $effect(() => {
    const signature = (tracks.data?.items ?? []).map((track) => track.id).join(',');
    if (signature !== lastPageSignature) {
      lastPageSignature = signature;
      extra = [];
      extraCursor = undefined;
    }
  });

  const list = $derived([...(tracks.data?.items ?? []), ...extra]);
  const total = $derived(list.reduce((sum, track) => sum + (track.duration_ms ?? 0), 0));
  const hasMore = $derived(extraCursor === undefined ? !!tracks.data?.next_cursor : !!extraCursor);

  async function loadMore() {
    const cursor = extraCursor === undefined ? (tracks.data?.next_cursor ?? null) : extraCursor;
    if (!cursor) return;
    loadingMore = true;
    try {
      const page = await catalog.albumTracks(albumId, { limit: PAGE_SIZE, cursor });
      extra = [...extra, ...page.items];
      extraCursor = page.next_cursor ?? null;
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      loadingMore = false;
    }
  }

  async function play(start = 0) {
    await playTracks(list, start).catch((error) => toast.error(errorMessage(error)));
  }

  async function shuffle() {
    const copy = [...list];
    for (let i = copy.length - 1; i > 0; i -= 1) {
      const j = Math.floor(Math.random() * (i + 1));
      [copy[i], copy[j]] = [copy[j], copy[i]];
    }
    await playTracks(copy, 0).catch((error) => toast.error(errorMessage(error)));
  }
</script>

{#if album.isLoading}
  <div class="loading"><Spinner /></div>
{:else if album.data}
  <div class="album">
    <header>
      <div class="art">
        <Cover
          kind="album"
          id={albumId}
          size={1024}
          alt={album.data.title}
          radius="var(--radius-lg)"
        />
      </div>
      <div class="meta">
        <p class="eyebrow">Album</p>
        <h1 class="editorial">{album.data.title}</h1>
        <p class="sub">
          {album.data.artist ?? 'Unknown artist'}{album.data.release_year
            ? ` · ${album.data.release_year}`
            : ''}
        </p>
        <p class="counts">{album.data.track_count} tracks · {formatLongDuration(total)}</p>
        <div class="controls">
          <button class="primary" onclick={() => play(0)}
            ><Play size={16} fill="currentColor" /> Play</button
          >
          <button class="ghost" onclick={shuffle}><Shuffle size={15} /> Shuffle</button>
        </div>
      </div>
    </header>
    <TrackList tracks={list} showAlbum={false} />
    {#if hasMore}
      <div class="more">
        <button onclick={loadMore} disabled={loadingMore}
          >{loadingMore ? 'Loading…' : 'Load more tracks'}</button
        >
      </div>
    {/if}
  </div>
{/if}

<style>
  .album {
    max-width: 1000px;
    margin: 0 auto;
    padding-top: 18px;
  }
  .loading {
    display: grid;
    place-items: center;
    padding: 60px;
  }
  header {
    display: grid;
    grid-template-columns: 220px minmax(0, 1fr);
    gap: 26px;
    align-items: end;
    margin-bottom: 26px;
  }
  .art {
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
    font-size: clamp(34px, 6vw, 54px);
    line-height: 1.02;
  }
  .sub {
    margin: 8px 0 0;
    color: var(--text-muted);
  }
  .counts {
    margin: 6px 0 0;
    color: var(--text-faint);
    font-size: 12px;
  }
  .controls {
    display: flex;
    gap: 8px;
    margin-top: 18px;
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
  }
  @media (max-width: 760px) {
    header {
      grid-template-columns: 1fr;
    }
    .art {
      width: 180px;
    }
  }
</style>
