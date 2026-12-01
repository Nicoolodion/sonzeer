<script lang="ts">
  import type { Playlist } from '$lib/api/types';
  import Cover from './Cover.svelte';

  let { playlist }: { playlist: Playlist } = $props();
</script>

<a class="card" href={`/playlists/${playlist.id}`}>
  <div class="mosaic">
    <Cover kind="playlist" id={playlist.id} size={512} alt={playlist.name} />
  </div>
  <p class="title">{playlist.name}</p>
  <p class="sub">
    {playlist.track_count} tracks · {playlist.ready_count} ready
  </p>
</a>

<style>
  .card {
    display: grid;
    gap: 8px;
    min-width: 0;
  }
  .mosaic {
    position: relative;
    filter: saturate(0.95);
  }
  .mosaic::after {
    content: '';
    position: absolute;
    inset: 0;
    border-radius: var(--radius-md);
    border: 1px solid rgb(255 255 255 / 0.06);
  }
  .title {
    margin: 6px 0 0;
    font-size: 13.5px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .sub {
    margin: 0;
    color: var(--text-muted);
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .card:hover .title {
    color: var(--accent);
  }
</style>
