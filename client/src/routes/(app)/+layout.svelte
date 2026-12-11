<script lang="ts">
  import { goto } from '$app/navigation';
  import { onMount } from 'svelte';

  import ActivityDrawer from '$lib/components/activity/ActivityDrawer.svelte';
  import CommandPalette from '$lib/components/layout/CommandPalette.svelte';
  import LyricsPanel from '$lib/components/layout/LyricsPanel.svelte';
  import MobileNav from '$lib/components/layout/MobileNav.svelte';
  import NowPlayingSheet from '$lib/components/layout/NowPlayingSheet.svelte';
  import PlayerBar from '$lib/components/layout/PlayerBar.svelte';
  import QueuePanel from '$lib/components/layout/QueuePanel.svelte';
  import Sidebar from '$lib/components/layout/Sidebar.svelte';
  import TopBar from '$lib/components/layout/TopBar.svelte';
  import { player } from '$lib/stores/player.svelte';
  import { profile } from '$lib/stores/profile.svelte';
  import { connectivity } from '$lib/stores/connectivity.svelte';
  import { ui } from '$lib/stores/ui.svelte';

  let { children } = $props();
  let keyboardBound = false;

  $effect(() => {
    if (profile.status === 'anonymous') {
      const target = profile.profile ? '/login' : '/welcome';
      void goto(target);
    }
  });

  // On phones lyrics live inside the now-playing sheet, never in the separate
  // full-screen panel. Route any mobile lyrics state there.
  $effect(() => {
    if (ui.mobile && ui.lyricsOpen && !ui.nowPlayingOpen && player.item) {
      ui.nowPlayingOpen = true;
    }
  });

  onMount(() => {
    const viewport = window.matchMedia('(max-width: 900px)');
    const syncViewport = () => (ui.mobile = viewport.matches);
    syncViewport();
    viewport.addEventListener('change', syncViewport);

    if (keyboardBound) {
      return () => viewport.removeEventListener('change', syncViewport);
    }
    keyboardBound = true;
    const onKey = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null;
      const typing =
        target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.tagName === 'SELECT' ||
          target.isContentEditable);
      if (typing) return;
      if (event.code === 'Space') {
        const inControl = target?.closest?.(
          'button, a, [role="button"], [role="menuitem"], [contenteditable="true"]'
        );
        if (inControl) return;
        event.preventDefault();
        void import('$lib/api/client').then(({ player }) => player.toggle().catch(() => {}));
      }
      if (event.altKey && event.key === 'ArrowRight') {
        void import('$lib/api/client').then(({ player }) => player.next().catch(() => {}));
      }
      if (event.altKey && event.key === 'ArrowLeft') {
        void import('$lib/api/client').then(({ player }) => player.previous().catch(() => {}));
      }
      if (event.key === 'Escape') {
        ui.nowPlayingOpen = false;
        ui.queueOpen = false;
        ui.activityOpen = false;
        ui.lyricsOpen = false;
      }
      if (
        !event.repeat &&
        !event.metaKey &&
        !event.ctrlKey &&
        !event.altKey &&
        (event.key === 'l' || event.key === 'L')
      ) {
        const inControl = target?.closest?.(
          'button, a, [role="button"], [role="menuitem"], [contenteditable="true"]'
        );
        if (inControl || !player.item) return;
        event.preventDefault();
        ui.lyricsOpen = !ui.lyricsOpen;
        if (ui.lyricsOpen) {
          ui.queueOpen = false;
          ui.nowPlayingOpen = ui.mobile;
        }
      }
    };
    window.addEventListener('keydown', onKey);
    return () => {
      viewport.removeEventListener('change', syncViewport);
      window.removeEventListener('keydown', onKey);
    };
  });
</script>

{#if profile.status === 'loading'}
  <div class="boot">
    <span class="mark">S</span>
    <p>Connecting to your library…</p>
  </div>
{:else if profile.authenticated}
  <div class="shell" class:compact={ui.density === 'compact'}>
    <Sidebar />
    <div class="main">
      <TopBar />
      {#if !connectivity.online}
        <div class="banner">You are offline. Playback of buffered audio may continue.</div>
      {/if}
      <main class="content">{@render children()}</main>
      <PlayerBar />
    </div>
    <QueuePanel />
    {#if ui.lyricsOpen && !ui.nowPlayingOpen && !ui.mobile}
      <LyricsPanel />
    {/if}
    <ActivityDrawer />
    <NowPlayingSheet />
    <MobileNav />
    <CommandPalette />
  </div>
{/if}

<style>
  .shell {
    display: flex;
    height: 100dvh;
    overflow: hidden;
  }
  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    height: 100dvh;
  }
  .content {
    flex: 1;
    overflow-y: auto;
    padding: 8px clamp(16px, 3vw, 40px) 40px;
    scroll-behavior: smooth;
  }
  @media (max-width: 900px) {
    .content {
      padding-bottom: calc(64px + env(safe-area-inset-bottom));
    }
  }
  .compact :global(.row) {
    padding-block: 3px;
  }
  .banner {
    padding: 7px 18px;
    font-size: 12px;
    background: color-mix(in oklab, var(--warning) 14%, var(--surface-1));
    color: var(--warning);
    border-bottom: 1px solid var(--border);
  }
  .boot {
    height: 100dvh;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 12px;
    color: var(--text-muted);
  }
  .mark {
    width: 54px;
    height: 54px;
    border-radius: 16px;
    display: grid;
    place-items: center;
    border: 1px solid var(--border-strong);
    background: var(--surface-1);
    color: var(--accent);
    font-family: var(--font-serif);
    font-size: 30px;
  }
</style>
