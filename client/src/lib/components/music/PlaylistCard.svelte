<script lang="ts">
  import { Trash2 } from 'lucide-svelte';

  import type { Playlist } from '$lib/api/types';
  import Cover from './Cover.svelte';

  let {
    playlist,
    onremove
  }: {
    playlist: Playlist;
    onremove?: (playlist: Playlist) => void;
  } = $props();
</script>

<div class="card">
  <a class="link" href={`/playlists/${playlist.id}`}>
    <div class="mosaic">
      <Cover kind="playlist" id={playlist.id} size={256} alt={playlist.name} />
    </div>
    <p class="title">{playlist.name}</p>
    <p class="sub">
      {playlist.track_count} tracks · {playlist.ready_count} ready
    </p>
  </a>

  {#if onremove}
    <button
      class="remove"
      onclick={() => onremove(playlist)}
      aria-label={`Remove ${playlist.name} from Sonzeer`}
      title="Remove from Sonzeer (Spotify is not touched)"
    >
      <Trash2 size={14} />
    </button>
  {/if}
</div>

<style>
  .card {
    position: relative;
    min-width: 0;
  }
  .link {
    display: grid;
    gap: 8px;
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
  .link:hover .title {
    color: var(--accent);
  }
  .remove {
    position: absolute;
    top: 8px;
    right: 8px;
    width: 30px;
    height: 30px;
    display: grid;
    place-items: center;
    border: 1px solid var(--border);
    border-radius: 999px;
    background: color-mix(in oklab, var(--surface-1) 82%, transparent);
    color: var(--text-muted);
    backdrop-filter: blur(10px);
    cursor: pointer;
    opacity: 0;
    transform: translateY(-2px);
    transition:
      opacity var(--motion-fast) var(--ease-out-soft),
      transform var(--motion-fast) var(--ease-out-soft),
      color var(--motion-fast) var(--ease-out-soft);
  }
  .card:hover .remove,
  .remove:focus-visible {
    opacity: 1;
    transform: translateY(0);
  }
  .remove:hover {
    color: var(--danger);
    border-color: color-mix(in oklab, var(--danger) 45%, var(--border));
    background: var(--surface-2);
  }
  @media (hover: none) {
    .remove {
      opacity: 1;
      transform: none;
    }
  }
</style>
