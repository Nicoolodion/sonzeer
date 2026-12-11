<script lang="ts">
  import { page } from '$app/state';
  import { goto } from '$app/navigation';
  import { createQuery } from '@tanstack/svelte-query';
  import { Heart, Home, ListMusic, Plus, Search, Settings, Shield } from 'lucide-svelte';
  import { toast } from 'svelte-sonner';

  import { errorMessage } from '$lib/api/errors';
  import { playlists as playlistsApi } from '$lib/api/client';
  import { queries } from '$lib/api/queries';
  import { t } from '$lib/i18n/en';
  import { profile } from '$lib/stores/profile.svelte';
  import { ui } from '$lib/stores/ui.svelte';

  const profileId = $derived(profile.profile?.id ?? null);
  const playlistsQuery = createQuery(() => ({
    ...queries.playlists(profileId ?? ''),
    enabled: !!profileId
  }));

  let dialog = $state<HTMLDialogElement | null>(null);
  let name = $state('');
  let creating = $state(false);

  const nav = [
    { href: '/', label: t('nav.home'), icon: Home },
    { href: '/search', label: t('nav.search'), icon: Search },
    { href: '/playlists', label: t('nav.playlists'), icon: ListMusic },
    { href: '/favorites', label: t('nav.favorites'), icon: Heart }
  ];

  function isActive(href: string): boolean {
    const path = page.url.pathname;
    if (href === '/') return path === '/';
    if (href === '/playlists') {
      return (
        path === '/playlists' ||
        path.startsWith('/playlists/') ||
        path === '/library' ||
        path.startsWith('/library/')
      );
    }
    return path === href || path.startsWith(`${href}/`);
  }

  async function create(event: SubmitEvent) {
    event.preventDefault();
    if (!name.trim()) return;
    creating = true;
    try {
      const created = await playlistsApi.create({ name: name.trim() });
      dialog?.close();
      name = '';
      await playlistsQuery.refetch();
      await goto(`/playlists/${created.id}`);
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      creating = false;
    }
  }
</script>

<aside class="sidebar" class:collapsed={!ui.sidebarOpen}>
  <div class="brand">
    <span class="mark">S</span>
    {#if ui.sidebarOpen}<span class="wordmark">Sonzeer</span>{/if}
  </div>

  <nav>
    {#each nav as item (item.href)}
      <a href={item.href} class:active={isActive(item.href)} title={item.label}>
        <item.icon size={17} />
        {#if ui.sidebarOpen}<span>{item.label}</span>{/if}
      </a>
    {/each}
  </nav>

  <div class="section">
    <div class="section-head">
      {#if ui.sidebarOpen}<span>Playlists</span>{/if}
      <button
        class="add"
        onclick={() => dialog?.showModal()}
        title="New playlist"
        aria-label="New playlist"
      >
        <Plus size={14} />
      </button>
    </div>
    <div class="playlists">
      {#if playlistsQuery.isLoading}
        <p class="hint">Loading…</p>
      {:else if (playlistsQuery.data?.items.length ?? 0) === 0}
        {#if ui.sidebarOpen}<p class="hint">No playlists yet</p>{/if}
      {:else}
        {#each playlistsQuery.data?.items ?? [] as playlist (playlist.id)}
          <a
            href={`/playlists/${playlist.id}`}
            class="playlist"
            class:active={page.url.pathname === `/playlists/${playlist.id}`}
          >
            <span class="dot"></span>
            {#if ui.sidebarOpen}
              <span class="name">{playlist.name}</span>
              <span class="count">{playlist.track_count}</span>
            {/if}
          </a>
        {/each}
      {/if}
    </div>
  </div>

  <div class="bottom">
    {#if profile.isAdmin}
      <a href="/admin" class="plain" class:active={page.url.pathname.startsWith('/admin')}>
        <Shield size={16} />
        {#if ui.sidebarOpen}<span>{t('nav.admin')}</span>{/if}
      </a>
    {/if}
    <a href="/settings" class="plain" class:active={page.url.pathname.startsWith('/settings')}>
      <Settings size={16} />
      {#if ui.sidebarOpen}<span>{t('nav.settings')}</span>{/if}
    </a>
  </div>
</aside>

<dialog bind:this={dialog} class="dialog panel">
  <form onsubmit={create} class="form">
    <h3>New playlist</h3>
    <input bind:value={name} placeholder="Playlist name" />
    <div class="actions">
      <button type="button" class="ghost" onclick={() => dialog?.close()}>Cancel</button>
      <button type="submit" class="primary" disabled={creating}>Create</button>
    </div>
  </form>
</dialog>

<style>
  .sidebar {
    width: 236px;
    flex: 0 0 auto;
    display: flex;
    flex-direction: column;
    gap: 18px;
    padding: 18px 12px 14px;
    border-right: 1px solid var(--border);
    background: color-mix(in oklab, var(--bg) 82%, transparent);
    min-height: 0;
  }
  .sidebar.collapsed {
    width: 62px;
    padding-inline: 8px;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 4px 8px;
  }
  .mark {
    width: 32px;
    height: 32px;
    border-radius: 10px;
    display: grid;
    place-items: center;
    background: var(--surface-2);
    border: 1px solid var(--border-strong);
    font-family: var(--font-serif);
    color: var(--accent);
    font-size: 19px;
  }
  .wordmark {
    font-family: var(--font-serif);
    font-size: 19px;
  }
  nav,
  .playlists {
    display: grid;
    gap: 2px;
  }
  nav a,
  .plain,
  .playlist {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 10px;
    border-radius: 9px;
    color: var(--text-muted);
    font-size: 13px;
    min-height: 34px;
  }
  nav a:hover,
  .plain:hover,
  .playlist:hover {
    background: var(--surface-2);
    color: var(--text);
  }
  nav a.active,
  .plain.active,
  .playlist.active {
    color: var(--text);
    background: var(--accent-soft);
  }
  .section {
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
    flex: 1;
  }
  .section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 10px;
    font-size: 10px;
    text-transform: uppercase;
    letter-spacing: 0.16em;
    color: var(--text-faint);
  }
  .add {
    background: none;
    border: 0;
    color: var(--text-faint);
    cursor: pointer;
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    border-radius: 6px;
  }
  .add:hover {
    background: var(--surface-2);
    color: var(--text);
  }
  .playlists {
    overflow-y: auto;
    min-height: 0;
  }
  .playlist {
    justify-content: flex-start;
    gap: 8px;
  }
  .dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--text-faint);
    flex: 0 0 auto;
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    flex: 1;
  }
  .count {
    font-size: 11px;
    color: var(--text-faint);
  }
  .bottom {
    display: grid;
    gap: 2px;
    border-top: 1px solid var(--border);
    padding-top: 8px;
  }
  .hint {
    margin: 4px 10px;
    font-size: 12px;
    color: var(--text-faint);
  }
  .dialog {
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    padding: max(20px, env(safe-area-inset-top)) max(20px, env(safe-area-inset-right))
      max(20px, env(safe-area-inset-bottom)) max(20px, env(safe-area-inset-left));
    color: var(--text);
    width: min(360px, 92vw);
    max-height: calc(100dvh - env(safe-area-inset-top) - env(safe-area-inset-bottom) - 24px);
    overflow: auto;
    box-shadow: var(--shadow-2);
  }
  .dialog::backdrop {
    background: rgb(0 0 0 / 0.55);
    backdrop-filter: blur(4px);
  }
  .form {
    display: grid;
    gap: 14px;
  }
  h3 {
    margin: 0;
    font-family: var(--font-serif);
    font-size: 20px;
    font-weight: 400;
  }
  input {
    padding: 10px 12px;
    border-radius: 9px;
    border: 1px solid var(--border);
    background: var(--surface-2);
    color: var(--text);
    font: inherit;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  .primary {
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
  @media (max-width: 900px) {
    .sidebar {
      display: none;
    }
  }
</style>
