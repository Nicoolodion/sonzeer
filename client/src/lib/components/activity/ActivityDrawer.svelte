<script lang="ts">
  import { X } from 'lucide-svelte';
  import { toast } from 'svelte-sonner';

  import { jobs } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { relativeTimeMs } from '$lib/audio/format';
  import { activity } from '$lib/stores/activity.svelte';
  import { player } from '$lib/stores/player.svelte';
  import { ui } from '$lib/stores/ui.svelte';

  async function cancel(jobId: string) {
    await jobs.cancel(jobId).catch((error) => toast.error(errorMessage(error)));
  }

  async function retry(jobId: string) {
    await jobs.retry(jobId).catch((error) => toast.error(errorMessage(error)));
  }

  const activeItems = $derived(activity.active);
  const recentItems = $derived(activity.recent);
</script>

{#if ui.activityOpen}
  <aside class="drawer panel">
    <header>
      <div>
        <p class="label">Live</p>
        <h3>Activity</h3>
      </div>
      <button class="icon" onclick={() => (ui.activityOpen = false)} aria-label="Close activity"
        ><X size={16} /></button
      >
    </header>

    <div class="body">
      {#if !activity.online}
        <p class="offline">Reconnecting… live updates are paused.</p>
      {/if}

      <section>
        <h4>In progress</h4>
        {#if activeItems.length === 0}
          <p class="empty">Nothing running. Fetch, preview and import jobs appear here.</p>
        {:else}
          {#each activeItems as event (event.job_id)}
            <article class="card">
              <div class="head">
                <span class="kind">{event.kind.replaceAll('_', ' ')}</span>
                <span class="phase">{event.phase}</span>
              </div>
              <p class="message">{event.message || 'Working…'}</p>
              {#if event.progress !== null && event.progress !== undefined}
                <div class="bar">
                  <span style={`width:${Math.round((event.progress ?? 0) * 100)}%`}></span>
                </div>
              {/if}
              <div class="foot">
                <span class="time">Started {relativeTimeMs(event.startedAt)}</span>
                <button class="text" onclick={() => cancel(event.job_id)}>Cancel</button>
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
          <p class="empty">No recent jobs.</p>
        {:else}
          {#each recentItems as event (event.job_id)}
            <article class="card terminal" class:failed={event.state === 'failed'}>
              <div class="head">
                <span class="kind">{event.kind.replaceAll('_', ' ')}</span>
                <span class="state" class:bad={event.state === 'failed'}>{event.state}</span>
              </div>
              <p class="message">{event.message}</p>
              <div class="foot">
                <span class="time">{relativeTimeMs(event.finishedAt ?? event.startedAt)}</span>
                {#if event.state === 'failed' || event.state === 'cancelled'}
                  <button class="text" onclick={() => retry(event.job_id)}>Retry</button>
                {/if}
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
  header {
    display: flex;
    justify-content: space-between;
    align-items: start;
    padding: 16px;
    border-bottom: 1px solid var(--border);
  }
  .label {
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
    width: 28px;
    height: 28px;
    border-radius: 7px;
    display: grid;
    place-items: center;
  }
  .icon:hover {
    background: var(--surface-2);
    color: var(--text);
  }
  .body {
    padding: 12px 14px 24px;
    overflow-y: auto;
    display: grid;
    gap: 18px;
  }
  h4 {
    margin: 4px 0 8px;
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.14em;
    color: var(--text-faint);
    font-weight: 600;
  }
  .section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  .section-head h4 {
    margin-bottom: 8px;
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
  .card {
    border: 1px solid var(--border);
    border-radius: 12px;
    padding: 10px 12px;
    display: grid;
    gap: 6px;
    background: var(--surface-1);
    margin-bottom: 8px;
  }
  .card.failed {
    border-color: color-mix(in oklab, var(--danger) 35%, var(--border));
  }
  .head {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    font-size: 11px;
  }
  .kind {
    text-transform: capitalize;
    color: var(--text);
  }
  .phase,
  .state {
    color: var(--text-faint);
  }
  .state.bad {
    color: var(--danger);
  }
  .message {
    margin: 0;
    font-size: 12.5px;
    color: var(--text-muted);
  }
  .bar {
    height: 3px;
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
  .foot {
    display: flex;
    justify-content: space-between;
    align-items: center;
    font-size: 11px;
    color: var(--text-faint);
  }
  .text {
    background: none;
    border: 0;
    color: var(--accent);
    cursor: pointer;
    font-size: 11px;
  }
  .empty {
    margin: 0;
    color: var(--text-faint);
    font-size: 12.5px;
  }
  .hint {
    margin: 0;
    font-size: 11px;
    color: var(--text-faint);
  }
</style>
