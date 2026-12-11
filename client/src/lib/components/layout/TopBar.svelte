<script lang="ts">
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { Activity, ChevronLeft, ChevronRight, PanelLeft, Search } from 'lucide-svelte';
  import { onMount } from 'svelte';

  import { switchProfile } from '$lib/app';
  import { errorMessage } from '$lib/api/errors';
  import { t } from '$lib/i18n/en';
  import { activity } from '$lib/stores/activity.svelte';
  import { profile } from '$lib/stores/profile.svelte';
  import { ui } from '$lib/stores/ui.svelte';

  let query = $state('');
  let switching = $state(false);

  onMount(() => {
    query = page.url.searchParams.get('q') ?? '';
  });

  function submit(event: SubmitEvent) {
    event.preventDefault();
    if (!query.trim()) return;
    void goto(`/search?q=${encodeURIComponent(query.trim())}`);
  }

  async function changeProfile(event: Event) {
    const select = event.target as HTMLSelectElement;
    const id = select.value;
    if (!id || id === profile.profile?.id) return;
    switching = true;
    try {
      await switchProfile(id);
      await goto('/');
    } catch (error) {
      console.error(errorMessage(error));
    } finally {
      switching = false;
    }
  }
</script>

<header class="topbar">
  <button
    class="icon"
    onclick={() => (ui.sidebarOpen = !ui.sidebarOpen)}
    aria-label="Toggle sidebar"
  >
    <PanelLeft size={17} />
  </button>
  <div class="history">
    <button class="icon" onclick={() => history.back()} aria-label="Back"
      ><ChevronLeft size={17} /></button
    >
    <button class="icon" onclick={() => history.forward()} aria-label="Forward"
      ><ChevronRight size={17} /></button
    >
  </div>

  <form class="search" onsubmit={submit}>
    <Search size={15} />
    <input
      bind:value={query}
      placeholder={t('search.placeholder')}
      aria-label={t('common.search')}
    />
    <kbd>⌘K</kbd>
  </form>

  <div class="right">
    <button
      class="icon bell"
      class:active={ui.activityOpen}
      onclick={() => (ui.activityOpen = !ui.activityOpen)}
      aria-label={t('nav.activity')}
    >
      <Activity size={17} />
      {#if activity.activeCount > 0}<span class="badge">{activity.activeCount}</span>{/if}
    </button>

    {#if profile.items.length > 1}
      <select
        class="switcher"
        value={profile.profile?.id ?? ''}
        onchange={changeProfile}
        disabled={switching}
        aria-label="Server"
      >
        {#each profile.items as server (server.id)}
          <option value={server.id}>{server.server_name}</option>
        {/each}
      </select>
    {:else if profile.profile}
      <span class="server">{profile.profile.server_name}</span>
    {/if}

    <a class="avatar" href="/settings/account" title={profile.displayName}>
      {profile.displayName.slice(0, 1).toUpperCase()}
    </a>
  </div>
</header>

<style>
  .topbar {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: calc(12px + env(safe-area-inset-top)) max(18px, env(safe-area-inset-right)) 12px
      max(18px, env(safe-area-inset-left));
    border-bottom: 1px solid var(--border);
    min-height: 58px;
  }
  .icon {
    width: 32px;
    height: 32px;
    display: grid;
    place-items: center;
    border-radius: 9px;
    border: 0;
    background: none;
    color: var(--text-muted);
    cursor: pointer;
    position: relative;
  }
  .icon:hover,
  .icon.active {
    background: var(--surface-2);
    color: var(--text);
  }
  .history {
    display: flex;
    gap: 2px;
  }
  .search {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 9px;
    min-width: 120px;
    max-width: 520px;
    padding: 8px 12px;
    border-radius: 10px;
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text-muted);
  }
  .search input {
    flex: 1;
    border: 0;
    background: none;
    color: var(--text);
    font: inherit;
    font-size: 13px;
    outline: none;
  }
  kbd {
    font-size: 10px;
    border: 1px solid var(--border);
    border-radius: 5px;
    padding: 1px 5px;
    color: var(--text-faint);
  }
  .right {
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .badge {
    position: absolute;
    top: 2px;
    right: 2px;
    min-width: 15px;
    height: 15px;
    border-radius: 999px;
    background: var(--accent);
    color: var(--accent-contrast);
    font-size: 9px;
    display: grid;
    place-items: center;
    padding: 0 3px;
  }
  .switcher {
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 9px;
    color: var(--text);
    padding: 6px 8px;
    font: inherit;
    font-size: 12px;
    max-width: 160px;
  }
  .server {
    font-size: 12px;
    color: var(--text-muted);
  }
  .avatar {
    width: 30px;
    height: 30px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    background: var(--accent-soft);
    color: var(--accent);
    font-size: 13px;
    font-weight: 600;
  }
  @media (max-width: 900px) {
    .icon {
      width: 44px;
      height: 44px;
    }
    .avatar {
      width: 40px;
      height: 40px;
    }
  }
  @media (max-width: 700px) {
    .history,
    kbd,
    .server,
    .switcher {
      display: none;
    }
  }
</style>
