<script lang="ts">
  import { createQuery } from '@tanstack/svelte-query';
  import { toast } from 'svelte-sonner';

  import { library as libraryApi } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { queries } from '$lib/api/queries';
  import type { Track } from '$lib/api/types';
  import { profile } from '$lib/stores/profile.svelte';
  import TrackList from '$lib/components/music/TrackList.svelte';
  import Spinner from '$lib/components/primitives/Spinner.svelte';

  const PAGE_SIZE = 60;
  const profileId = $derived(profile.profile?.id ?? '');
  const favorites = createQuery(() => ({
    ...queries.favorites(profileId, { limit: PAGE_SIZE }),
    enabled: !!profile.profile?.id
  }));

  let extra: Track[] = $state([]);
  /** undefined = no extra page requested yet, null = no further pages. */
  let extraCursor = $state<string | null | undefined>(undefined);
  let loadingMore = $state(false);
  let lastPageSignature = '';

  $effect(() => {
    const signature = (favorites.data?.items ?? []).map((track) => track.id).join(',');
    if (signature !== lastPageSignature) {
      lastPageSignature = signature;
      extra = [];
      extraCursor = undefined;
    }
  });

  const tracks = $derived([...(favorites.data?.items ?? []), ...extra]);
  const hasMore = $derived(
    extraCursor === undefined ? !!favorites.data?.next_cursor : !!extraCursor
  );

  async function loadMore() {
    const cursor = extraCursor === undefined ? (favorites.data?.next_cursor ?? null) : extraCursor;
    if (!cursor) return;
    loadingMore = true;
    try {
      const page = await libraryApi.list({
        favorites: true,
        limit: PAGE_SIZE,
        cursor
      });
      extra = [...extra, ...page.items];
      extraCursor = page.next_cursor ?? null;
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      loadingMore = false;
    }
  }
</script>

<div class="page">
  <header>
    <p class="eyebrow">Loved</p>
    <h1 class="editorial">Favorites</h1>
    <p class="sub">{tracks.length} tracks</p>
  </header>
  {#if favorites.isLoading}
    <div class="loading"><Spinner /></div>
  {:else}
    <TrackList
      {tracks}
      emptyTitle="No favorites yet"
      emptyDetail="Tap the heart on a track to keep it here."
    />
    {#if hasMore}
      <div class="more">
        <button onclick={loadMore} disabled={loadingMore}
          >{loadingMore ? 'Loading…' : 'Load more'}</button
        >
      </div>
    {/if}
  {/if}
</div>

<style>
  .page {
    max-width: 1000px;
    margin: 0 auto;
    padding-top: 16px;
  }
  header {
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
  .sub {
    margin: 6px 0 0;
    color: var(--text-muted);
    font-size: 12.5px;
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
