<script lang="ts">
  import { page } from '$app/state';
  import { createQuery } from '@tanstack/svelte-query';
  import { toast } from 'svelte-sonner';

  import { catalog } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { queries } from '$lib/api/queries';
  import type { Album, Track } from '$lib/api/types';
  import { profile } from '$lib/stores/profile.svelte';
  import AlbumCard from '$lib/components/music/AlbumCard.svelte';
  import TrackList from '$lib/components/music/TrackList.svelte';
  import Cover from '$lib/components/music/Cover.svelte';
  import Spinner from '$lib/components/primitives/Spinner.svelte';

  const PAGE_SIZE = 60;
  const artistId = $derived(page.params.id ?? '');
  const profileId = $derived(profile.profile?.id ?? '');
  const artist = createQuery(() => ({
    ...queries.artist(profileId, artistId),
    enabled: !!artistId
  }));
  const albums = createQuery(() => ({
    ...queries.artistAlbums(profileId, artistId, { limit: PAGE_SIZE }),
    enabled: !!artistId
  }));
  const tracks = createQuery(() => ({
    ...queries.artistTracks(profileId, artistId, { limit: PAGE_SIZE }),
    enabled: !!artistId
  }));

  let extraAlbums: Album[] = $state([]);
  let extraAlbumCursor = $state<string | null | undefined>(undefined);
  let loadingMoreAlbums = $state(false);
  let lastAlbumSignature = '';

  let extraTracks: Track[] = $state([]);
  let extraTrackCursor = $state<string | null | undefined>(undefined);
  let loadingMoreTracks = $state(false);
  let lastTrackSignature = '';

  $effect(() => {
    const signature = (albums.data?.items ?? []).map((album) => album.id).join(',');
    if (signature !== lastAlbumSignature) {
      lastAlbumSignature = signature;
      extraAlbums = [];
      extraAlbumCursor = undefined;
    }
  });

  $effect(() => {
    const signature = (tracks.data?.items ?? []).map((track) => track.id).join(',');
    if (signature !== lastTrackSignature) {
      lastTrackSignature = signature;
      extraTracks = [];
      extraTrackCursor = undefined;
    }
  });

  const albumItems = $derived([...(albums.data?.items ?? []), ...extraAlbums]);
  const trackItems = $derived([...(tracks.data?.items ?? []), ...extraTracks]);
  const hasMoreAlbums = $derived(
    extraAlbumCursor === undefined ? !!albums.data?.next_cursor : !!extraAlbumCursor
  );
  const hasMoreTracks = $derived(
    extraTrackCursor === undefined ? !!tracks.data?.next_cursor : !!extraTrackCursor
  );

  async function loadMoreAlbums() {
    const cursor =
      extraAlbumCursor === undefined ? (albums.data?.next_cursor ?? null) : extraAlbumCursor;
    if (!cursor) return;
    loadingMoreAlbums = true;
    try {
      const page = await catalog.artistAlbums(artistId, { limit: PAGE_SIZE, cursor });
      extraAlbums = [...extraAlbums, ...page.items];
      extraAlbumCursor = page.next_cursor ?? null;
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      loadingMoreAlbums = false;
    }
  }

  async function loadMoreTracks() {
    const cursor =
      extraTrackCursor === undefined ? (tracks.data?.next_cursor ?? null) : extraTrackCursor;
    if (!cursor) return;
    loadingMoreTracks = true;
    try {
      const page = await catalog.artistTracks(artistId, { limit: PAGE_SIZE, cursor });
      extraTracks = [...extraTracks, ...page.items];
      extraTrackCursor = page.next_cursor ?? null;
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      loadingMoreTracks = false;
    }
  }
</script>

{#if artist.isLoading}
  <div class="loading"><Spinner /></div>
{:else if artist.data}
  <div class="artist">
    <header>
      <div class="portrait">
        <Cover kind="artist" id={artistId} size={512} alt={artist.data.name} radius="50%" />
      </div>
      <div>
        <p class="eyebrow">Artist</p>
        <h1 class="editorial">{artist.data.name}</h1>
        <p class="counts">{artist.data.album_count} albums · {artist.data.track_count} tracks</p>
      </div>
    </header>

    {#if albumItems.length > 0}
      <h2>Albums</h2>
      <div class="grid">
        {#each albumItems as album (album.id)}<AlbumCard {album} />{/each}
      </div>
      {#if hasMoreAlbums}
        <div class="more">
          <button onclick={loadMoreAlbums} disabled={loadingMoreAlbums}
            >{loadingMoreAlbums ? 'Loading…' : 'Load more albums'}</button
          >
        </div>
      {/if}
    {/if}

    {#if trackItems.length > 0}
      <h2>Top tracks</h2>
      <TrackList tracks={trackItems} />
      {#if hasMoreTracks}
        <div class="more">
          <button onclick={loadMoreTracks} disabled={loadingMoreTracks}
            >{loadingMoreTracks ? 'Loading…' : 'Load more tracks'}</button
          >
        </div>
      {/if}
    {/if}
  </div>
{/if}

<style>
  .artist {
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
    display: flex;
    gap: 24px;
    align-items: end;
    margin-bottom: 24px;
  }
  .portrait {
    width: 150px;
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
    font-size: clamp(32px, 5vw, 48px);
  }
  .counts {
    margin: 6px 0 0;
    color: var(--text-faint);
    font-size: 12px;
  }
  h2 {
    margin: 28px 0 12px;
    font-family: var(--font-serif);
    font-weight: 400;
    font-size: 24px;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(150px, 1fr));
    gap: 18px;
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
  @media (max-width: 700px) {
    header {
      flex-direction: column;
      align-items: start;
    }
    .portrait {
      width: 110px;
    }
  }
</style>
