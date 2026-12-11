<script lang="ts">
  import { t } from '$lib/i18n/en';
  import { player } from '$lib/stores/player.svelte';
  import { ui } from '$lib/stores/ui.svelte';
  import LyricsView from '$lib/components/layout/LyricsView.svelte';
</script>

{#if ui.lyricsOpen && player.item && !(ui.mobile && ui.nowPlayingOpen)}
  <aside class="lyrics panel" aria-label={t('lyrics.title')}>
    <LyricsView variant="panel" onclose={() => (ui.lyricsOpen = false)} />
  </aside>
{/if}

<style>
  .lyrics {
    position: fixed;
    top: 58px;
    right: 0;
    bottom: 64px;
    width: min(420px, 92vw);
    z-index: 50;
    border-left: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    overflow: hidden;
    box-shadow: var(--shadow-1);
  }
  @media (max-width: 719px) {
    .lyrics {
      top: 0;
      bottom: 0;
      left: 0;
      right: 0;
      width: 100%;
      border-left: 0;
    }
  }
</style>
