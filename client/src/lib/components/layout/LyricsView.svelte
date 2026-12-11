<script lang="ts">
  import { createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { Mic2, RefreshCw, X } from 'lucide-svelte';
  import { onDestroy } from 'svelte';
  import { toast } from 'svelte-sonner';

  import { catalog, player as playerApi } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { qk, queries } from '$lib/api/queries';
  import { activeLineIndex, parseLrc, parsePlain } from '$lib/audio/lyrics';
  import { t } from '$lib/i18n/en';
  import { player } from '$lib/stores/player.svelte';
  import { profile } from '$lib/stores/profile.svelte';
  import { ui } from '$lib/stores/ui.svelte';
  import Skeleton from '$lib/components/primitives/Skeleton.svelte';
  import Spinner from '$lib/components/primitives/Spinner.svelte';

  let {
    variant = 'panel',
    onclose
  }: {
    variant?: 'panel' | 'inline';
    onclose?: () => void;
  } = $props();

  const POLL_INTERVAL_MS = 2_000;
  const POLL_LIMIT = 15;
  const SCROLL_PAUSE_MS = 4_000;

  const queryClient = useQueryClient();

  const trackId = $derived(player.item?.track_id ?? '');
  const profileId = $derived(profile.profile?.id ?? '');
  const queryKey = $derived(qk.lyrics(profileId, trackId));

  const lyricsQuery = createQuery(() => queries.lyrics(profileId, trackId, !!trackId));

  const data = $derived(lyricsQuery.data);
  const status = $derived(data?.status ?? null);
  const lrcText = $derived(data?.lrc ?? '');
  const plainText = $derived(data?.plain ?? '');
  const syncedLines = $derived(parseLrc(lrcText));
  const plainLines = $derived(parsePlain(plainText));
  const hasSynced = $derived(data?.synced === true && syncedLines.length > 0);
  const provider = $derived(data?.provider && data.provider !== 'none' ? data.provider : null);

  const duration = $derived(player.duration || player.item?.duration_ms || 0);
  const activeIndex = $derived(hasSynced ? activeLineIndex(syncedLines, player.position) : -1);

  let refreshing = $state(false);
  let pollNonce = $state(0);
  let listEl = $state<HTMLOListElement | undefined>();
  let autoScrollPaused = $state(false);
  let pauseTimer: ReturnType<typeof setTimeout> | null = null;

  function pauseAutoScroll(): void {
    autoScrollPaused = true;
    if (pauseTimer) clearTimeout(pauseTimer);
    pauseTimer = setTimeout(() => {
      autoScrollPaused = false;
      pauseTimer = null;
    }, SCROLL_PAUSE_MS);
  }

  // Poll while the server reports the Lyrics fetch is queued. The effect owns
  // the interval and always clears it on track change, close or unmount.
  $effect(() => {
    const current = status;
    const runId = pollNonce;
    if (current !== 'queued' || runId < 0) return;

    let polls = 0;
    const timer = setInterval(() => {
      polls += 1;
      if (polls > POLL_LIMIT) {
        clearInterval(timer);
        return;
      }
      if (!lyricsQuery.isFetching) {
        void queryClient.invalidateQueries({ queryKey });
      }
    }, POLL_INTERVAL_MS);

    return () => clearInterval(timer);
  });

  // Follow the active line, unless the user just scrolled by hand.
  $effect(() => {
    const index = activeIndex;
    const container = listEl;
    const paused = autoScrollPaused;
    if (paused || index < 0 || !container) return;

    const line = container.querySelector<HTMLElement>(`[data-line-index="${index}"]`);
    if (!line) return;

    const target = line.offsetTop - container.clientHeight / 2 + line.offsetHeight / 2;
    container.scrollTo({
      top: Math.max(0, target),
      behavior: ui.reducedMotion ? 'auto' : 'smooth'
    });
  });

  // Wheel and touch scrolling pause auto-follow so the list does not fight the
  // user. Listeners are passive and removed with the element.
  $effect(() => {
    const container = listEl;
    if (!container) return;

    const onIntent = () => pauseAutoScroll();
    container.addEventListener('wheel', onIntent, { passive: true });
    container.addEventListener('touchmove', onIntent, { passive: true });

    return () => {
      container.removeEventListener('wheel', onIntent);
      container.removeEventListener('touchmove', onIntent);
    };
  });

  onDestroy(() => {
    if (pauseTimer) clearTimeout(pauseTimer);
  });

  async function refresh(): Promise<void> {
    if (!trackId || refreshing) return;
    refreshing = true;
    try {
      const next = await catalog.refreshLyrics(trackId);
      queryClient.setQueryData(queryKey, next);
      pollNonce += 1;
      void queryClient.invalidateQueries({ queryKey });
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      refreshing = false;
    }
  }

  function retry(): void {
    if (status === 'missing' || status === 'instrumental') {
      void refresh();
    } else {
      void lyricsQuery.refetch();
    }
  }

  function canSeek(timeMs: number): boolean {
    return duration > 0 && timeMs >= 0 && timeMs <= duration;
  }

  async function seek(timeMs: number): Promise<void> {
    if (!canSeek(timeMs)) return;
    try {
      await playerApi.seek(timeMs);
      // Clicking a lyric line is a play intent, like Spotify's lyrics view.
      if (!player.playing) await playerApi.play();
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  function close(): void {
    onclose?.();
  }
</script>

<div class="lyrics-view" class:inline={variant === 'inline'}>
  {#if variant === 'panel'}
    <header>
      <div class="head-text">
        <p class="label">{t('lyrics.title')}</p>
        <h2 class="track">{player.item?.title ?? ''}</h2>
        <p class="artist">{player.item?.artist || 'Unknown artist'}</p>
      </div>
      <div class="actions">
        <button
          class="icon"
          onclick={refresh}
          disabled={refreshing || !trackId}
          aria-label={t('lyrics.refresh')}
          title={t('lyrics.refresh')}
        >
          <span class="refresh-icon" class:spinning={refreshing}>
            <RefreshCw size={16} />
          </span>
        </button>
        <button
          class="icon"
          onclick={close}
          aria-label={t('lyrics.close')}
          title={t('lyrics.close')}
        >
          <X size={17} />
        </button>
      </div>
    </header>
  {/if}

  <div class="body">
    {#if lyricsQuery.isLoading}
      <div class="skeleton-lines" aria-label={t('lyrics.finding')}>
        <Skeleton width="62%" height="14px" />
        <Skeleton width="82%" height="14px" />
        <Skeleton width="48%" height="14px" />
        <Skeleton width="74%" height="14px" />
        <Skeleton width="56%" height="14px" />
        <Skeleton width="80%" height="14px" />
      </div>
    {:else if lyricsQuery.isError}
      <div class="state">
        <p class="state-title">{t('lyrics.error')}</p>
        <p class="state-sub">{errorMessage(lyricsQuery.error)}</p>
        <button class="retry" onclick={retry}>{t('lyrics.retry')}</button>
      </div>
    {:else if status === 'queued'}
      <div class="state finding">
        <Spinner size={20} label={t('lyrics.finding')} />
        <p class="state-title">{t('lyrics.finding')}</p>
        <div class="queued-lines" aria-hidden="true">
          <Skeleton width="70%" height="11px" />
          <Skeleton width="52%" height="11px" />
          <Skeleton width="64%" height="11px" />
        </div>
      </div>
    {:else if status === 'missing'}
      <div class="state">
        <Mic2 size={26} class="state-icon" />
        <p class="state-title">{t('lyrics.missing')}</p>
        <button class="retry" onclick={retry}>{t('lyrics.retry')}</button>
      </div>
    {:else if status === 'instrumental'}
      <div class="state">
        <Mic2 size={26} class="state-icon" />
        <p class="state-title">{t('lyrics.instrumental')}</p>
      </div>
    {:else if hasSynced}
      <div class="badge-row">
        <span class="badge">{t('lyrics.synced')}{provider ? ` · ${provider}` : ''}</span>
        {#if variant === 'inline'}
          <button
            class="refresh-inline"
            onclick={refresh}
            disabled={refreshing || !trackId}
            aria-label={t('lyrics.refresh')}
            title={t('lyrics.refresh')}
          >
            <span class="refresh-icon" class:spinning={refreshing}>
              <RefreshCw size={14} />
            </span>
          </button>
        {/if}
      </div>
      <ol class="lines" bind:this={listEl}>
        {#each syncedLines as line, index (index)}
          <li data-line-index={index}>
            <button
              class="line"
              class:active={index === activeIndex}
              class:seekable={canSeek(line.timeMs)}
              aria-current={index === activeIndex ? 'true' : undefined}
              disabled={!canSeek(line.timeMs)}
              onclick={() => seek(line.timeMs)}
            >
              {line.text}
            </button>
          </li>
        {/each}
      </ol>
    {:else if plainLines.length > 0}
      <div class="badge-row">
        <span class="badge">{t('lyrics.plain')}{provider ? ` · ${provider}` : ''}</span>
        {#if variant === 'inline'}
          <button
            class="refresh-inline"
            onclick={refresh}
            disabled={refreshing || !trackId}
            aria-label={t('lyrics.refresh')}
            title={t('lyrics.refresh')}
          >
            <span class="refresh-icon" class:spinning={refreshing}>
              <RefreshCw size={14} />
            </span>
          </button>
        {/if}
      </div>
      <div class="scroll plain-scroll">
        <div class="plain">
          {#each plainLines as line, index (index)}
            {#if line === ''}
              <div class="stanza-gap" aria-hidden="true"></div>
            {:else}
              <p>{line}</p>
            {/if}
          {/each}
        </div>
      </div>
    {:else}
      <div class="state">
        <Mic2 size={26} class="state-icon" />
        <p class="state-title">{t('lyrics.missing')}</p>
        <button class="retry" onclick={retry}>{t('lyrics.retry')}</button>
      </div>
    {/if}
  </div>
</div>

<style>
  .lyrics-view {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  .lyrics-view.inline {
    border-top: 1px solid var(--border);
  }
  header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 16px 16px 12px;
    border-bottom: 1px solid var(--border);
  }
  .head-text {
    min-width: 0;
  }
  .label {
    margin: 0 0 4px;
    font-size: 10px;
    text-transform: uppercase;
    letter-spacing: 0.16em;
    color: var(--text-faint);
  }
  .track {
    margin: 0;
    font-family: var(--font-serif);
    font-weight: 400;
    font-size: 22px;
    line-height: 1.15;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .artist {
    margin: 2px 0 0;
    font-size: 12px;
    color: var(--text-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 2px;
    flex: none;
  }
  .icon {
    width: 44px;
    height: 44px;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: 8px;
    background: none;
    color: var(--text-muted);
    cursor: pointer;
  }
  .icon:hover:not(:disabled) {
    background: var(--surface-2);
    color: var(--text);
  }
  .icon:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .refresh-icon {
    display: grid;
    place-items: center;
  }
  .refresh-icon.spinning {
    animation: spin 900ms linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  .body {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .skeleton-lines {
    display: grid;
    gap: 12px;
    padding: 18px 16px;
  }
  .badge-row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 12px 16px 0;
  }
  .inline .badge-row {
    padding: 4px 0 0;
  }
  .badge {
    display: inline-block;
    padding: 3px 9px;
    border: 1px solid var(--border);
    border-radius: 999px;
    font-size: 10px;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--text-faint);
  }
  .refresh-inline {
    margin-left: auto;
    width: 40px;
    height: 40px;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: 8px;
    background: none;
    color: var(--text-faint);
    cursor: pointer;
  }
  .refresh-inline:hover:not(:disabled) {
    background: var(--surface-2);
    color: var(--text);
  }
  .refresh-inline:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .lines {
    position: relative;
    list-style: none;
    margin: 0;
    padding: 8px 8px calc(24px + env(safe-area-inset-bottom));
    overflow-y: auto;
    flex: 1;
    min-height: 0;
    display: grid;
    gap: 2px;
    align-content: start;
  }
  .inline .lines {
    padding: 4px 0 calc(12px + env(safe-area-inset-bottom));
  }
  .line {
    width: 100%;
    padding: 8px 10px;
    border: 0;
    border-radius: 8px;
    background: none;
    color: var(--text-muted);
    text-align: left;
    font: inherit;
    font-size: 14.5px;
    line-height: 1.45;
    cursor: pointer;
    transition:
      color var(--motion-fast) var(--ease-out-soft),
      background var(--motion-fast) var(--ease-out-soft);
  }
  .line.seekable:hover {
    background: var(--surface-2);
    color: var(--text);
  }
  .line:disabled {
    cursor: default;
  }
  .line.active {
    color: var(--accent);
    font-size: 16.5px;
    font-weight: 500;
    background: color-mix(in oklab, var(--accent) 8%, transparent);
  }
  .scroll {
    overflow-y: auto;
    flex: 1;
    min-height: 0;
  }
  .plain-scroll {
    padding: 12px 20px calc(28px + env(safe-area-inset-bottom));
  }
  .inline .plain-scroll {
    padding: 8px 0 calc(16px + env(safe-area-inset-bottom));
  }
  .plain {
    font-size: 14.5px;
    line-height: 1.85;
    color: var(--text-muted);
  }
  .plain p {
    margin: 0;
    white-space: pre-wrap;
  }
  .stanza-gap {
    height: 14px;
  }
  .state {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    padding: 32px 24px;
    text-align: center;
  }
  :global(.state-icon) {
    color: var(--text-faint);
  }
  .state-title {
    margin: 0;
    font-family: var(--font-serif);
    font-size: 19px;
    color: var(--text);
  }
  .state-sub {
    margin: 0;
    max-width: 30ch;
    font-size: 12.5px;
    color: var(--text-muted);
  }
  .retry {
    margin-top: 4px;
    padding: 7px 16px;
    border: 1px solid var(--border);
    border-radius: 999px;
    background: none;
    color: var(--text-muted);
    font-size: 12.5px;
    cursor: pointer;
  }
  .retry:hover {
    border-color: var(--border-strong);
    color: var(--text);
  }
  .queued-lines {
    width: min(240px, 80%);
    display: grid;
    gap: 8px;
    margin-top: 4px;
    justify-items: center;
  }
  @media (max-width: 719px) {
    header {
      padding-top: calc(16px + env(safe-area-inset-top));
      padding-left: max(16px, env(safe-area-inset-left));
      padding-right: max(16px, env(safe-area-inset-right));
    }
    .track {
      font-size: 24px;
    }
  }
</style>
