<script lang="ts">
  import { createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { goto } from '$app/navigation';
  import { Library, Plus } from 'lucide-svelte';
  import { toast } from 'svelte-sonner';

  import { playlists as playlistsApi } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { queries } from '$lib/api/queries';
  import type { Playlist } from '$lib/api/types';
  import { profile } from '$lib/stores/profile.svelte';
  import PlaylistCard from '$lib/components/music/PlaylistCard.svelte';
  import SpotifyImportDialog from '$lib/components/spotify/SpotifyImportDialog.svelte';
  import EmptyState from '$lib/components/primitives/EmptyState.svelte';
  import Spinner from '$lib/components/primitives/Spinner.svelte';

  const profileId = $derived(profile.profile?.id ?? '');
  const queryClient = useQueryClient();
  let importDialog = $state<{ open: () => void } | null>(null);
  const list = createQuery(() => ({
    ...queries.playlists(profileId),
    enabled: !!profile.profile?.id
  }));
  let dialog = $state<HTMLDialogElement | null>(null);
  let name = $state('');
  let description = $state('');
  let busy = $state(false);

  async function onSpotifyImported(playlistIds: string[]) {
    await queryClient.invalidateQueries({ queryKey: ['playlists', profileId] });
    if (playlistIds.length === 1) await goto(`/playlists/${playlistIds[0]}`);
  }

  async function create(event: SubmitEvent) {
    event.preventDefault();
    if (!name.trim()) return;
    busy = true;
    try {
      const created = await playlistsApi.create({
        name: name.trim(),
        description: description.trim()
      });
      dialog?.close();
      await goto(`/playlists/${created.id}`);
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      busy = false;
    }
  }

  async function removePlaylist(playlist: Playlist) {
    const confirmed = confirm(
      `Remove “${playlist.name}” from Sonzeer?\n\nThis only deletes it here. The playlist stays untouched on Spotify.`
    );
    if (!confirmed) return;
    try {
      await playlistsApi.remove(playlist.id);
      toast.success('Playlist removed from Sonzeer');
      await queryClient.invalidateQueries({ queryKey: ['playlists', profileId] });
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }
</script>

<div class="page">
  <header>
    <div>
      <p class="eyebrow">Collections</p>
      <h1 class="editorial">Playlists</h1>
    </div>
    <div class="actions">
      <button class="ghost import" onclick={() => importDialog?.open()}>Import from Spotify</button>
      <button class="primary" onclick={() => dialog?.showModal()}
        ><Plus size={15} /> New playlist</button
      >
    </div>
  </header>

  <a class="pinned" href="/library">
    <span class="pinned-art"><Library size={26} strokeWidth={1.6} /></span>
    <span class="pinned-text">
      <span class="pinned-title">Library</span>
      <span class="pinned-sub">Songs, albums and artists</span>
    </span>
  </a>

  {#if list.isLoading}
    <div class="loading"><Spinner /></div>
  {:else if (list.data?.items.length ?? 0) === 0}
    <EmptyState
      title="No playlists yet"
      detail="Playlists keep your library organized and can mirror to Spotify."
    >
      <button class="primary" onclick={() => dialog?.showModal()}>Create one</button>
    </EmptyState>
  {:else}
    <div class="grid">
      {#each list.data?.items ?? [] as playlist (playlist.id)}
        <PlaylistCard {playlist} onremove={removePlaylist} />
      {/each}
    </div>
  {/if}
</div>

<dialog bind:this={dialog} class="dialog panel">
  <form onsubmit={create} class="form">
    <h3>New playlist</h3>
    <input bind:value={name} placeholder="Name" required />
    <textarea bind:value={description} placeholder="Description (optional)" rows="3"></textarea>
    <div class="actions">
      <button type="button" class="ghost" onclick={() => dialog?.close()}>Cancel</button>
      <button type="submit" class="primary" disabled={busy}>Create</button>
    </div>
  </form>
</dialog>

<SpotifyImportDialog bind:this={importDialog} onimported={onSpotifyImported} />

<style>
  .page {
    max-width: 1100px;
    margin: 0 auto;
    padding-top: 16px;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: end;
    gap: 16px;
    margin-bottom: 20px;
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
  .actions {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(160px, 1fr));
    gap: 20px;
  }
  .pinned {
    display: flex;
    align-items: center;
    gap: 14px;
    margin-bottom: 22px;
    padding: 14px 16px;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    background: var(--surface-1);
    min-height: 68px;
  }
  .pinned:hover {
    border-color: var(--border-strong);
  }
  .pinned-art {
    display: grid;
    place-items: center;
    width: 42px;
    height: 42px;
    flex: none;
    border-radius: 11px;
    background: var(--accent-soft);
    color: var(--accent);
  }
  .pinned-text {
    display: grid;
    gap: 2px;
    min-width: 0;
  }
  .pinned-title {
    font-size: 14px;
    font-weight: 600;
  }
  .pinned-sub {
    font-size: 12px;
    color: var(--text-muted);
  }
  .pinned:hover .pinned-title {
    color: var(--accent);
  }
  .primary {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    background: var(--accent);
    color: var(--accent-contrast);
    border: 0;
    padding: 9px 18px;
    border-radius: 999px;
    cursor: pointer;
    font-weight: 600;
  }
  .ghost {
    background: none;
    border: 0;
    color: var(--text-muted);
    cursor: pointer;
  }
  .loading {
    display: grid;
    place-items: center;
    padding: 48px;
  }
  .dialog {
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    padding: max(20px, env(safe-area-inset-top)) max(20px, env(safe-area-inset-right))
      max(20px, env(safe-area-inset-bottom)) max(20px, env(safe-area-inset-left));
    width: min(400px, 92vw);
    max-height: calc(100dvh - env(safe-area-inset-top) - env(safe-area-inset-bottom) - 24px);
    overflow: auto;
    color: var(--text);
    box-shadow: var(--shadow-2);
  }
  .dialog::backdrop {
    background: rgb(0 0 0 / 0.55);
    backdrop-filter: blur(4px);
  }
  .form {
    display: grid;
    gap: 12px;
  }
  h3 {
    margin: 0;
    font-family: var(--font-serif);
    font-size: 20px;
  }
  input,
  textarea {
    padding: 10px 12px;
    border-radius: 9px;
    border: 1px solid var(--border);
    background: var(--surface-2);
    color: var(--text);
    font: inherit;
    resize: vertical;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
