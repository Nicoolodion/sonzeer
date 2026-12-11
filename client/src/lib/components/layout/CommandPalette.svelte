<script lang="ts">
  import { goto } from '$app/navigation';
  import { onMount } from 'svelte';
  import {
    ArrowRight,
    Heart,
    Home,
    Library,
    ListMusic,
    Search,
    Settings,
    Shield
  } from 'lucide-svelte';

  import { ui } from '$lib/stores/ui.svelte';
  import { profile } from '$lib/stores/profile.svelte';

  let input = $state('');
  let dialog = $state<HTMLDialogElement | null>(null);

  const actions = [
    { id: 'home', label: 'Home', href: '/', icon: Home },
    { id: 'search', label: 'Search', href: '/search', icon: Search },
    { id: 'library', label: 'Library', href: '/library', icon: Library },
    { id: 'favorites', label: 'Favorites', href: '/favorites', icon: Heart },
    { id: 'playlists', label: 'Playlists', href: '/playlists', icon: ListMusic },
    { id: 'settings', label: 'Settings', href: '/settings', icon: Settings }
  ];

  const visible = $derived(
    actions.filter((action) => {
      if (action.id === 'admin' && !profile.isAdmin) return false;
      if (!input.trim()) return true;
      return action.label.toLowerCase().includes(input.trim().toLowerCase());
    })
  );

  function open() {
    ui.commandOpen = true;
    dialog?.showModal();
    setTimeout(() => {
      const field = dialog?.querySelector('input');
      field?.focus();
    }, 30);
  }

  function close() {
    ui.commandOpen = false;
    dialog?.close();
    input = '';
  }

  async function go(href: string) {
    close();
    await goto(href);
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (visible.length > 0) {
      await go(visible[0].href);
      return;
    }
    if (input.trim()) {
      close();
      await goto(`/search?q=${encodeURIComponent(input.trim())}`);
    }
  }

  onMount(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
        event.preventDefault();
        if (ui.commandOpen) close();
        else open();
      }
      if (event.key === 'Escape' && ui.commandOpen) close();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });
</script>

<dialog bind:this={dialog} class="palette panel" onclose={() => (ui.commandOpen = false)}>
  <form onsubmit={submit}>
    <div class="field">
      <Search size={15} />
      <input bind:value={input} placeholder="Go to… or search music" aria-label="Command" />
      <kbd>esc</kbd>
    </div>
    <div class="results">
      {#if visible.length === 0}
        <p class="hint">Press Enter to search for “{input}”.</p>
      {:else}
        {#each visible as action (action.id)}
          <button type="button" class="action" onclick={() => go(action.href)}>
            <action.icon size={15} />
            <span>{action.label}</span>
            <ArrowRight size={13} class="arrow" />
          </button>
        {/each}
        {#if input.trim()}
          <button
            type="button"
            class="action"
            onclick={() => go(`/search?q=${encodeURIComponent(input.trim())}`)}
          >
            <Search size={15} />
            <span>Search for “{input.trim()}”</span>
            <ArrowRight size={13} class="arrow" />
          </button>
        {/if}
      {/if}
    </div>
    {#if profile.isAdmin}
      <button type="button" class="action" onclick={() => go('/admin')}>
        <Shield size={15} />
        <span>Admin</span>
        <ArrowRight size={13} class="arrow" />
      </button>
    {/if}
  </form>
</dialog>

<style>
  .palette {
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-lg);
    padding: 0;
    width: min(560px, 92vw);
    max-height: calc(100dvh - env(safe-area-inset-top) - env(safe-area-inset-bottom) - 24px);
    overflow: auto;
    color: var(--text);
    box-shadow: var(--shadow-2);
    background: var(--surface-1);
    margin-top: max(12vh, calc(16px + env(safe-area-inset-top)));
  }
  .palette::backdrop {
    background: rgb(0 0 0 / 0.5);
    backdrop-filter: blur(4px);
  }
  .field {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 14px 16px;
    border-bottom: 1px solid var(--border);
    color: var(--text-muted);
  }
  .field input {
    flex: 1;
    border: 0;
    background: none;
    color: var(--text);
    font: inherit;
    font-size: 15px;
    outline: none;
  }
  kbd {
    font-size: 10px;
    border: 1px solid var(--border);
    border-radius: 5px;
    padding: 1px 5px;
    color: var(--text-faint);
  }
  .results {
    padding: 6px;
    max-height: 46vh;
    overflow-y: auto;
    display: grid;
    gap: 2px;
  }
  .action {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 9px 10px;
    border: 0;
    background: none;
    color: var(--text);
    border-radius: 8px;
    cursor: pointer;
    text-align: left;
    font-size: 13px;
    width: 100%;
  }
  .action:hover {
    background: var(--surface-2);
  }
  :global(.arrow) {
    margin-left: auto;
    color: var(--text-faint);
  }
  .hint {
    margin: 0;
    padding: 10px;
    font-size: 12px;
    color: var(--text-faint);
  }
</style>
