<script lang="ts">
  import { page } from '$app/state';
  import { Heart, Home, Library, Search, Settings } from 'lucide-svelte';
  import { t } from '$lib/i18n/en';
  import { player } from '$lib/stores/player.svelte';
  import { ui } from '$lib/stores/ui.svelte';
  import Cover from '$lib/components/music/Cover.svelte';
  import { Play, Pause } from 'lucide-svelte';
  import { player as playerApi } from '$lib/api/client';

  const tabs = [
    { href: '/', label: t('nav.home'), icon: Home },
    { href: '/search', label: t('nav.search'), icon: Search },
    { href: '/library', label: t('nav.library'), icon: Library },
    { href: '/favorites', label: t('nav.favorites'), icon: Heart },
    { href: '/settings', label: t('nav.settings'), icon: Settings }
  ];

  function active(href: string): boolean {
    const path = page.url.pathname;
    return href === '/' ? path === '/' : path.startsWith(href);
  }

  async function toggle() {
    await playerApi.toggle().catch(() => {});
  }
</script>

<nav class="mobile">
  {#if player.item}
    <div class="mini">
      <button class="mini-open" onclick={() => (ui.nowPlayingOpen = true)}>
        <span class="art"
          ><Cover
            kind="track"
            id={player.item.track_id}
            size={128}
            alt={player.item.title}
            radius="7px"
          /></span
        >
        <span class="meta">
          <span class="title">{player.item.title}</span>
          <span class="sub">{player.item.artist}</span>
        </span>
      </button>
      <button class="play" onclick={toggle} aria-label={player.playing ? 'Pause' : 'Play'}>
        {#if player.playing}<Pause size={17} fill="currentColor" />{:else}<Play
            size={17}
            fill="currentColor"
          />{/if}
      </button>
    </div>
  {/if}

  <div class="tabs">
    {#each tabs as tab (tab.href)}
      <a href={tab.href} class:active={active(tab.href)}>
        <tab.icon size={19} />
        <span>{tab.label}</span>
      </a>
    {/each}
  </div>
</nav>

<style>
  .mobile {
    display: none;
    position: fixed;
    left: 0;
    right: 0;
    bottom: 0;
    z-index: 35;
    background: color-mix(in oklab, var(--surface-1) 96%, transparent);
    border-top: 1px solid var(--border);
    backdrop-filter: blur(16px);
    padding-bottom: env(safe-area-inset-bottom);
  }
  .mini {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 12px;
    border-bottom: 1px solid var(--border);
  }
  .mini-open {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
    padding: 0;
    background: none;
    border: 0;
    color: var(--text);
    text-align: left;
  }
  .art {
    width: 38px;
  }
  .meta {
    flex: 1;
    min-width: 0;
    display: grid;
    gap: 1px;
  }
  .title {
    font-size: 12.5px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .sub {
    font-size: 11px;
    color: var(--text-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .play {
    width: 34px;
    height: 34px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    background: var(--accent);
    color: var(--accent-contrast);
  }
  .tabs {
    display: grid;
    grid-template-columns: repeat(5, 1fr);
  }
  .tabs a {
    display: grid;
    justify-items: center;
    gap: 2px;
    padding: 8px 0 7px;
    color: var(--text-faint);
    font-size: 9.5px;
  }
  .tabs a.active {
    color: var(--accent);
  }
  @media (max-width: 900px) {
    .mobile {
      display: block;
    }
  }
</style>
