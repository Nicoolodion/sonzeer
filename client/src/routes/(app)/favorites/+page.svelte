<script lang="ts">
  import { createQuery } from '@tanstack/svelte-query';
  import { queries } from '$lib/api/queries';
  import { profile } from '$lib/stores/profile.svelte';
  import TrackList from '$lib/components/music/TrackList.svelte';
  import Spinner from '$lib/components/primitives/Spinner.svelte';

  const profileId = $derived(profile.profile?.id ?? '');
  const favorites = createQuery(() => ({
    ...queries.favorites(profileId),
    enabled: !!profile.profile?.id
  }));
</script>

<div class="page">
  <header>
    <p class="eyebrow">Loved</p>
    <h1 class="editorial">Favorites</h1>
    <p class="sub">{favorites.data?.items.length ?? 0} tracks</p>
  </header>
  {#if favorites.isLoading}
    <div class="loading"><Spinner /></div>
  {:else}
    <TrackList
      tracks={favorites.data?.items ?? []}
      emptyTitle="No favorites yet"
      emptyDetail="Tap the heart on a track to keep it here."
    />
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
  .loading {
    display: grid;
    place-items: center;
    padding: 48px;
  }
</style>
