<script lang="ts">
  import {
    Activity,
    Clock,
    Download,
    Headphones,
    Library,
    ListMusic,
    LoaderCircle,
    RefreshCw,
    RotateCcw,
    ShieldCheck,
    Upload,
    X
  } from 'lucide-svelte';
  import { toast } from 'svelte-sonner';

  import { catalog, jobs, playlists } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import type { JobEvent } from '$lib/api/types';
  import { relativeTimeMs } from '$lib/audio/format';
  import { activity, type ActivityEntry } from '$lib/stores/activity.svelte';
  import { player } from '$lib/stores/player.svelte';
  import { ui } from '$lib/stores/ui.svelte';

  type Label = { title: string; subtitle?: string };

  const KIND_LABELS: Record<string, string> = {
    fetch_audio: 'Audio download',
    fetch_preview: 'Preview',
    promote_preview: 'Preview promote',
    import_spotify_playlist: 'Spotify import',
    sync_spotify_playlist: 'Spotify sync',
    push_spotify_playlist: 'Spotify push',
    recheck_lossless: 'Lossless check',
    library_scan: 'Library scan',
    cleanup_previews: 'Cleanup',
    cleanup_job_events: 'Cleanup'
  };

  const PHASE_LABELS: Record<string, string> = {
    searching: 'Searching',
    downloading: 'Downloading',
    verifying: 'Verifying',
    filing: 'Filing',
    resolving: 'Resolving',
    importing: 'Importing',
    fetching: 'Fetching',
    available: 'Finishing',
    done: 'Finishing'
  };

  const GENERIC_MESSAGES = new Set([
    '',
    'acquired',
    'done',
    'succeeded',
    'ok',
    'finished',
    'complete',
    'completed',
    'available',
    'working',
    'imported',
    'synced'
  ]);

  let trackLabels = $state<Record<string, Label>>({});
  let playlistLabels = $state<Record<string, Label>>({});
  const loadingTrackLabels = new Set<string>();
  const loadingPlaylistLabels = new Set<string>();

  async function cancel(jobId: string) {
    await jobs.cancel(jobId).catch((error) => toast.error(errorMessage(error)));
  }

  async function retry(jobId: string) {
    await jobs.retry(jobId).catch((error) => toast.error(errorMessage(error)));
  }

  const activeItems = $derived(activity.active);
  const recentItems = $derived(activity.recent);

  async function loadTrackLabel(id: string) {
    if (trackLabels[id] || loadingTrackLabels.has(id)) return;
    loadingTrackLabels.add(id);
    try {
      const track = await catalog.track(id);
      trackLabels = {
        ...trackLabels,
        [id]: { title: track.title, subtitle: track.artist ?? undefined }
      };
    } catch {
      // The job can still be shown without a title.
    } finally {
      loadingTrackLabels.delete(id);
    }
  }

  async function loadPlaylistLabel(id: string) {
    if (playlistLabels[id] || loadingPlaylistLabels.has(id)) return;
    loadingPlaylistLabels.add(id);
    try {
      const playlist = await playlists.get(id);
      playlistLabels = { ...playlistLabels, [id]: { title: playlist.name } };
    } catch {
      // The job can still be shown without a title.
    } finally {
      loadingPlaylistLabels.delete(id);
    }
  }

  $effect(() => {
    if (!ui.activityOpen) return;
    for (const event of [...activeItems, ...recentItems]) {
      if (event.track_id && !trackLabels[event.track_id]) void loadTrackLabel(event.track_id);
      if (event.playlist_id && !playlistLabels[event.playlist_id])
        void loadPlaylistLabel(event.playlist_id);
    }
  });

  function titleCase(value: string): string {
    return value ? value.charAt(0).toUpperCase() + value.slice(1) : value;
  }

  function actionLabel(kind: string): string {
    return KIND_LABELS[kind] ?? titleCase(kind.replaceAll('_', ' '));
  }

  function phaseLabel(phase: string | null | undefined): string {
    if (!phase) return 'Working';
    return PHASE_LABELS[phase] ?? titleCase(phase.replaceAll('_', ' '));
  }

  function kindIcon(kind: string) {
    switch (kind) {
      case 'fetch_audio':
        return Download;
      case 'fetch_preview':
        return Headphones;
      case 'promote_preview':
      case 'push_spotify_playlist':
        return Upload;
      case 'import_spotify_playlist':
        return ListMusic;
      case 'sync_spotify_playlist':
        return RefreshCw;
      case 'recheck_lossless':
        return ShieldCheck;
      case 'library_scan':
        return Library;
      default:
        return Activity;
    }
  }

  function labelFor(event: ActivityEntry): Label | undefined {
    if (event.track_id && trackLabels[event.track_id]) return trackLabels[event.track_id];
    if (event.playlist_id && playlistLabels[event.playlist_id])
      return playlistLabels[event.playlist_id];
    return undefined;
  }

  function cleanMessage(message: string | null | undefined): string | null {
    const value = message?.trim() ?? '';
    if (!value || GENERIC_MESSAGES.has(value.toLowerCase())) return null;
    return value;
  }

  function dataStatus(event: JobEvent): string {
    const status = (event.data as Record<string, unknown> | undefined)?.status;
    return typeof status === 'string' ? status : '';
  }

  function successDetail(event: JobEvent): string {
    switch (event.kind) {
      case 'fetch_audio':
        return dataStatus(event) === 'already_available' ? 'Already in library' : 'Ready to play';
      case 'fetch_preview':
        return 'Preview ready';
      case 'promote_preview':
        return 'Promoted to library';
      case 'import_spotify_playlist':
        return 'Playlist imported';
      case 'sync_spotify_playlist':
        return 'Playlist synced';
      case 'push_spotify_playlist':
        return 'Playlist pushed to Spotify';
      case 'recheck_lossless':
        return 'Audio checked';
      case 'library_scan':
        return 'Library scanned';
      default:
        return 'Completed';
    }
  }

  function statusText(event: ActivityEntry): string {
    switch (event.state) {
      case 'queued':
        return 'Queued';
      case 'running':
        return phaseLabel(event.phase);
      case 'succeeded':
        return 'Done';
      case 'failed':
        return 'Failed';
      case 'cancelled':
        return 'Cancelled';
      default:
        return titleCase(event.state);
    }
  }

  function statusTone(event: ActivityEntry): 'running' | 'success' | 'failed' | 'neutral' {
    if (event.state === 'failed') return 'failed';
    if (event.state === 'succeeded') return 'success';
    if (event.state === 'running' || event.state === 'queued') return 'running';
    return 'neutral';
  }

  function detailText(event: ActivityEntry): string {
    if (event.state === 'failed') {
      return cleanMessage(event.message) ?? 'Something went wrong';
    }
    if (event.state === 'cancelled') return 'Stopped before finishing';
    if (event.state === 'succeeded') return successDetail(event);
    if (event.state === 'queued') return 'Waiting to start';
    return cleanMessage(event.message) ?? phaseLabel(event.phase);
  }

  function metaText(event: ActivityEntry): string {
    const hasLabel = Boolean(labelFor(event));
    const detail = detailText(event);
    return hasLabel ? `${actionLabel(event.kind)} · ${detail}` : detail;
  }
</script>

{#if ui.activityOpen}
  <aside class="drawer panel" aria-label="Activity">
    <header class="drawer-head">
      <div>
        <p class="eyebrow">Live</p>
        <h3>Activity</h3>
      </div>
      <button class="icon" onclick={() => (ui.activityOpen = false)} aria-label="Close activity">
        <X size={16} />
      </button>
    </header>

    <div class="body">
      {#if !activity.online}
        <p class="offline">Reconnecting… live updates are paused.</p>
      {/if}

      <section>
        <div class="section-head">
          <h4>In progress</h4>
          {#if activeItems.length > 0}
            <span class="count">{activeItems.length}</span>
          {/if}
        </div>

        {#if activeItems.length === 0}
          <div class="empty">
            <span class="empty-icon"><Activity size={18} /></span>
            <p class="empty-title">Nothing running</p>
            <p class="empty-sub">Fetches, previews and imports appear here while they work.</p>
          </div>
        {:else}
          {#each activeItems as event (event.job_id)}
            {@const Icon = kindIcon(event.kind)}
            {@const label = labelFor(event)}
            <article class="job running">
              <span class="glyph"><Icon size={16} strokeWidth={1.8} /></span>
              <div class="job-main">
                <div class="job-top">
                  <span class="job-title">{label?.title ?? actionLabel(event.kind)}</span>
                  <span class="state-pill running">
                    <LoaderCircle size={10} class="spin" />
                    {statusText(event)}
                  </span>
                </div>
                {#if label?.subtitle}
                  <p class="job-sub">{label.subtitle}</p>
                {/if}
                <div class="job-meta">
                  <span class="meta-text">{metaText(event)}</span>
                  <span class="time">Started {relativeTimeMs(event.startedAt)}</span>
                  <button
                    class="action"
                    onclick={() => cancel(event.job_id)}
                    aria-label="Cancel job"
                    title="Cancel"
                  >
                    <X size={13} />
                  </button>
                </div>
                {#if event.progress !== null && event.progress !== undefined}
                  <div class="bar">
                    <span style={`width:${Math.round((event.progress ?? 0) * 100)}%`}></span>
                  </div>
                {/if}
              </div>
            </article>
          {/each}
        {/if}
      </section>

      <section>
        <div class="section-head">
          <h4>Recent</h4>
          {#if recentItems.length > 0}
            <button class="text" onclick={() => activity.clearFinished()}>Clear</button>
          {/if}
        </div>

        {#if recentItems.length === 0}
          <div class="empty">
            <span class="empty-icon"><Clock size={18} /></span>
            <p class="empty-title">No recent jobs</p>
            <p class="empty-sub">Finished work shows up here with its result.</p>
          </div>
        {:else}
          {#each recentItems as event (event.job_id)}
            {@const Icon = kindIcon(event.kind)}
            {@const label = labelFor(event)}
            {@const tone = statusTone(event)}
            <article class="job" class:failed={event.state === 'failed'}>
              <span class="glyph"><Icon size={16} strokeWidth={1.8} /></span>
              <div class="job-main">
                <div class="job-top">
                  <span class="job-title">{label?.title ?? actionLabel(event.kind)}</span>
                  <span class="state-pill {tone}">{statusText(event)}</span>
                </div>
                {#if label?.subtitle}
                  <p class="job-sub">{label.subtitle}</p>
                {/if}
                <div class="job-meta">
                  <span class="meta-text" class:error={event.state === 'failed'}>
                    {metaText(event)}
                  </span>
                  <span class="time">{relativeTimeMs(event.finishedAt ?? event.startedAt)}</span>
                  {#if event.state === 'failed' || event.state === 'cancelled'}
                    <button
                      class="action"
                      onclick={() => retry(event.job_id)}
                      aria-label="Retry job"
                      title="Retry"
                    >
                      <RotateCcw size={13} />
                    </button>
                  {/if}
                </div>
              </div>
            </article>
          {/each}
        {/if}
      </section>

      {#if player.buffering}
        <p class="hint">Audio is buffering.</p>
      {/if}
    </div>
  </aside>
{/if}

<style>
  .drawer {
    position: fixed;
    top: 58px;
    right: 0;
    bottom: 64px;
    width: min(400px, 94vw);
    z-index: 41;
    border-left: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    background: color-mix(in oklab, var(--surface-1) 94%, transparent);
    box-shadow: var(--shadow-1);
  }
  .drawer-head {
    display: flex;
    justify-content: space-between;
    align-items: start;
    padding: 16px;
    border-bottom: 1px solid var(--border);
  }
  .eyebrow {
    margin: 0 0 2px;
    font-size: 10px;
    text-transform: uppercase;
    letter-spacing: 0.16em;
    color: var(--accent);
  }
  h3 {
    margin: 0;
    font-family: var(--font-serif);
    font-weight: 400;
    font-size: 22px;
  }
  .icon {
    background: none;
    border: 0;
    color: var(--text-muted);
    cursor: pointer;
    width: 44px;
    height: 44px;
    border-radius: 9px;
    display: grid;
    place-items: center;
  }
  .icon:hover {
    background: var(--surface-2);
    color: var(--text);
  }
  .body {
    padding: 14px 14px 26px;
    overflow-y: auto;
    display: grid;
    gap: 22px;
  }
  section {
    display: grid;
    gap: 8px;
  }
  .section-head {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  h4 {
    margin: 2px 0;
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.14em;
    color: var(--text-faint);
    font-weight: 600;
  }
  .count {
    display: inline-grid;
    place-items: center;
    min-width: 18px;
    height: 18px;
    padding: 0 5px;
    border-radius: 999px;
    background: var(--accent-soft);
    color: var(--accent);
    font-size: 10px;
    font-weight: 600;
  }
  .section-head .text {
    margin-left: auto;
  }
  .offline {
    margin: 0;
    padding: 9px 12px;
    border-radius: 10px;
    border: 1px solid color-mix(in oklab, var(--warning) 30%, var(--border));
    background: color-mix(in oklab, var(--warning) 10%, transparent);
    color: var(--warning);
    font-size: 12px;
  }
  .job {
    display: flex;
    gap: 11px;
    padding: 11px 12px;
    border: 1px solid var(--border);
    border-radius: 13px;
    background: color-mix(in oklab, var(--surface-1) 92%, var(--surface-2));
  }
  .job + .job {
    margin-top: 1px;
  }
  .job.failed {
    border-color: color-mix(in oklab, var(--danger) 32%, var(--border));
  }
  .glyph {
    width: 34px;
    height: 34px;
    flex: none;
    display: grid;
    place-items: center;
    border-radius: 10px;
    background: var(--surface-2);
    color: var(--text-muted);
  }
  .job.running .glyph {
    background: var(--accent-soft);
    color: var(--accent);
  }
  .job.failed .glyph {
    background: color-mix(in oklab, var(--danger) 14%, transparent);
    color: var(--danger);
  }
  .job-main {
    min-width: 0;
    flex: 1;
    display: grid;
    gap: 3px;
  }
  .job-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  .job-title {
    min-width: 0;
    font-size: 13px;
    font-weight: 600;
    color: var(--text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .job-sub {
    margin: 0;
    font-size: 11.5px;
    color: var(--text-faint);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .state-pill {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 2px 7px;
    border-radius: 999px;
    background: var(--surface-2);
    color: var(--text-muted);
    font-size: 9.5px;
    font-weight: 600;
    letter-spacing: 0.05em;
    text-transform: uppercase;
  }
  .state-pill.running {
    background: var(--accent-soft);
    color: var(--accent);
  }
  .state-pill.success {
    background: color-mix(in oklab, var(--success) 14%, transparent);
    color: var(--success);
  }
  .state-pill.failed {
    background: color-mix(in oklab, var(--danger) 14%, transparent);
    color: var(--danger);
  }
  .spin {
    animation: spin 1s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .spin {
      animation: none;
    }
  }
  .job-meta {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    font-size: 10.5px;
    color: var(--text-faint);
  }
  .meta-text {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .meta-text.error {
    color: var(--danger);
  }
  .time {
    margin-left: auto;
    flex: none;
  }
  .action {
    flex: none;
    width: 22px;
    height: 22px;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: 6px;
    background: none;
    color: var(--text-faint);
    cursor: pointer;
  }
  .action:hover {
    background: var(--surface-2);
    color: var(--text);
  }
  .bar {
    height: 3px;
    margin-top: 3px;
    border-radius: 2px;
    background: var(--surface-3);
    overflow: hidden;
  }
  .bar span {
    display: block;
    height: 100%;
    background: var(--accent);
    transition: width var(--motion-slow) var(--ease-out-soft);
  }
  .text {
    background: none;
    border: 0;
    color: var(--accent);
    cursor: pointer;
    font-size: 11px;
    padding: 0;
  }
  .empty {
    display: grid;
    justify-items: center;
    gap: 5px;
    padding: 20px 14px;
    border: 1px dashed var(--border);
    border-radius: 13px;
    text-align: center;
    background: color-mix(in oklab, var(--surface-1) 55%, transparent);
  }
  .empty-icon {
    width: 32px;
    height: 32px;
    display: grid;
    place-items: center;
    border-radius: 9px;
    background: var(--surface-2);
    color: var(--text-faint);
  }
  .empty-title {
    margin: 3px 0 0;
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text-muted);
  }
  .empty-sub {
    margin: 0;
    max-width: 240px;
    font-size: 11.5px;
    line-height: 1.45;
    color: var(--text-faint);
  }
  .hint {
    margin: 0;
    font-size: 11px;
    color: var(--text-faint);
  }
  @media (max-width: 900px) {
    .drawer {
      top: 0;
      bottom: 0;
      width: min(400px, 100%);
    }
    .drawer-head {
      padding-top: calc(16px + env(safe-area-inset-top));
      padding-left: max(16px, env(safe-area-inset-left));
      padding-right: max(16px, env(safe-area-inset-right));
    }
    .body {
      padding-bottom: calc(26px + env(safe-area-inset-bottom));
    }
  }
</style>
