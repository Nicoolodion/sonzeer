<script lang="ts">
  import type { Track } from '$lib/api/types';
  import EmptyState from '$lib/components/primitives/EmptyState.svelte';
  import TrackRow from './TrackRow.svelte';

  let {
    tracks,
    showAlbum = true,
    emptyTitle = 'No songs yet',
    emptyDetail = 'Search the catalog or import a playlist to fill this list.',
    contextLabel = ''
  }: {
    tracks: Track[];
    showAlbum?: boolean;
    emptyTitle?: string;
    emptyDetail?: string;
    contextLabel?: string;
  } = $props();
</script>

{#if tracks.length === 0}
  <EmptyState title={emptyTitle} detail={emptyDetail} />
{:else}
  <div class="list">
    {#each tracks as track, index (track.id)}
      <TrackRow {track} {index} {tracks} {showAlbum} {contextLabel} />
    {/each}
  </div>
{/if}

<style>
  .list {
    display: grid;
    gap: 2px;
  }
</style>
