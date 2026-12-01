<script lang="ts">
  import type { Album } from '$lib/api/types';
  import Cover from './Cover.svelte';

  let { album }: { album: Album } = $props();
</script>

<a class="card" href={`/albums/${album.id}`}>
  <Cover kind="album" id={album.id} size={512} alt={album.title} />
  <p class="title">{album.title}</p>
  <p class="sub">
    {album.artist ?? 'Unknown artist'}{album.release_year ? ` · ${album.release_year}` : ''}
  </p>
</a>

<style>
  .card {
    display: grid;
    gap: 8px;
    min-width: 0;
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
