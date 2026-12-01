<script lang="ts">
  import { page } from '$app/state';
  import { createQuery } from '@tanstack/svelte-query';
  import { queries } from '$lib/api/queries';
  import { profile } from '$lib/stores/profile.svelte';
  import AlbumCard from '$lib/components/music/AlbumCard.svelte';
  import TrackList from '$lib/components/music/TrackList.svelte';
  import Cover from '$lib/components/music/Cover.svelte';
  import Spinner from '$lib/components/primitives/Spinner.svelte';

  const artistId = $derived(page.params.id ?? '');
  const profileId = $derived(profile.profile?.id ?? '');
  const artist = createQuery(() => ({
    ...queries.artist(profileId, artistId),
    enabled: !!artistId
  }));
  const albums = createQuery(() => ({
    ...queries.artistAlbums(profileId, artistId),
    enabled: !!artistId
  }));
  const tracks = createQuery(() => ({
    ...queries.artistTracks(profileId, artistId),
    enabled: !!artistId
  }));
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

    {#if (albums.data?.items.length ?? 0) > 0}
      <h2>Albums</h2>
      <div class="grid">
        {#each albums.data?.items ?? [] as album (album.id)}<AlbumCard {album} />{/each}
      </div>
    {/if}

    {#if (tracks.data?.items.length ?? 0) > 0}
      <h2>Top tracks</h2>
      <TrackList tracks={tracks.data?.items ?? []} />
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
