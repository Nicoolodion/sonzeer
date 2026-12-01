<script lang="ts">
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { profile } from '$lib/stores/profile.svelte';

  let { children } = $props();

  const tabs = [
    { href: '/admin', label: 'Overview' },
    { href: '/admin/users', label: 'Users' },
    { href: '/admin/jobs', label: 'Jobs' },
    { href: '/admin/settings', label: 'Settings' },
    { href: '/admin/storage', label: 'Storage' },
    { href: '/admin/audit', label: 'Audit' },
    { href: '/admin/spotify', label: 'Spotify' }
  ];

  $effect(() => {
    if (profile.status === 'authenticated' && !profile.isAdmin) {
      void goto('/');
    }
  });
</script>

{#if profile.isAdmin}
  <div class="admin">
    <header>
      <p class="eyebrow">Administration</p>
      <nav>
        {#each tabs as tab (tab.href)}
          <a
            href={tab.href}
            class:active={tab.href === '/admin'
              ? page.url.pathname === '/admin'
              : page.url.pathname.startsWith(tab.href)}
          >
            {tab.label}
          </a>
        {/each}
      </nav>
    </header>
    <main>{@render children()}</main>
  </div>
{/if}

<style>
  .admin {
    max-width: 1120px;
    margin: 0 auto;
    padding-top: 16px;
  }
  header {
    margin-bottom: 18px;
  }
  .eyebrow {
    margin: 0 0 6px;
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.18em;
    color: var(--accent);
  }
  nav {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    border-bottom: 1px solid var(--border);
    padding-bottom: 8px;
  }
  nav a {
    padding: 7px 12px;
    border-radius: 8px;
    color: var(--text-muted);
    font-size: 12.5px;
  }
  nav a:hover {
    background: var(--surface-2);
    color: var(--text);
  }
  nav a.active {
    background: var(--accent-soft);
    color: var(--accent);
  }
</style>
