<script lang="ts">
  import { onDestroy } from 'svelte';
  import { Music, X } from 'lucide-svelte';
  import { toast } from 'svelte-sonner';

  import { spotify } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import type { SpotifyPlaylist, SpotifyStatus } from '$lib/api/types';
  import { startSpotifyLink, watchSpotifyLink, type SpotifyLink } from '$lib/spotify';
  import Cover from '$lib/components/music/Cover.svelte';
  import Spinner from '$lib/components/primitives/Spinner.svelte';

  let { onimported }: { onimported?: (playlistIds: string[]) => void } = $props();

  let dialog = $state<HTMLDialogElement | null>(null);
  let status = $state<SpotifyStatus | null>(null);
  let playlists = $state<SpotifyPlaylist[]>([]);
  let nextOffset = $state<number | null>(null);
  let loading = $state(false);
  let linking = $state(false);
  let importing = $state(false);
  let selected = $state<Set<string>>(new Set());
  let error = $state<string | null>(null);
  let link = $state<SpotifyLink | null>(null);
  let cancelWatch: (() => void) | null = null;

  export function open() {
    dialog?.showModal();
    void refresh();
  }

  onDestroy(() => cancelWatch?.());

  async function refresh() {
    loading = true;
    error = null;
    playlists = [];
    nextOffset = null;
    selected = new Set();
    try {
      const current = await spotify.status();
      status = current;
      if (!current.configured) return;
      if (current.linked) await loadPlaylists(0);
    } catch (cause) {
      error = errorMessage(cause);
    } finally {
      loading = false;
    }
  }

  async function loadPlaylists(offset: number) {
    const page = await spotify.playlists(offset, 50);
    playlists = offset === 0 ? page.items : [...playlists, ...page.items];
    nextOffset = page.next_offset ?? null;
  }

  async function connect() {
    linking = true;
    error = null;
    try {
      const result = await startSpotifyLink();
      link = result;
      cancelWatch?.();
      cancelWatch = watchSpotifyLink(
        result.expires_in,
        async (connected) => {
          status = connected;
          linking = false;
          await loadPlaylists(0);
          toast.success('Spotify connected');
        },
        () => {
          linking = false;
          toast.error('Spotify linking timed out');
        }
      );
    } catch (cause) {
      error = errorMessage(cause);
      linking = false;
    }
  }

  function toggle(id: string) {
    const next = new Set(selected);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    selected = next;
  }

  function selectAll() {
    selected =
      selected.size === playlists.length
        ? new Set()
        : new Set(playlists.map((playlist) => playlist.id));
  }

  async function importSelected() {
    const ids = [...selected];
    if (ids.length === 0) return;
    importing = true;
    error = null;
    const imported: string[] = [];
    let failed = 0;
    let lastError: string | null = null;
    for (const id of ids) {
      try {
        const result = await spotify.import(id);
        imported.push(result.playlist_id);
      } catch (cause) {
        failed += 1;
        lastError = errorMessage(cause);
      }
    }
    importing = false;
    if (imported.length > 0) {
      toast.success(
        `${imported.length} playlist${imported.length === 1 ? '' : 's'} queued for import.`
      );
      onimported?.(imported);
      dialog?.close();
    }
    if (failed > 0) {
      toast.error(
        `${failed} playlist${failed === 1 ? '' : 's'} could not be queued. ${lastError ?? ''}`
      );
    }
  }

  async function copyLink() {
    if (!link) return;
    await navigator.clipboard.writeText(link.authorize_url).catch(() => {});
    toast.success('Link copied');
  }
</script>

<dialog
  bind:this={dialog}
  class="dialog panel"
  onclose={() => {
    cancelWatch?.();
    cancelWatch = null;
    linking = false;
    link = null;
  }}
>
  <header class="head">
    <div>
      <p class="eyebrow">Spotify</p>
      <h3>Import from Spotify</h3>
    </div>
    <button class="icon" onclick={() => dialog?.close()} aria-label="Close"><X size={18} /></button>
  </header>

  {#if loading}
    <div class="loading"><Spinner /></div>
  {:else if status && !status.configured}
    <p class="hint">
      Spotify is not configured on the server. Set <code>SONZEER_SPOTIFY_CLIENT_ID</code> and
      <code>SONZEER_SPOTIFY_CLIENT_SECRET</code> in the server environment and restart it.
    </p>
  {:else if status && !status.linked}
    <div class="link-panel">
      <p class="hint">
        Link your Spotify account to choose which playlists to import. Sonzeer opens the
        authorization page and finishes the connection automatically.
      </p>
      <button class="primary" onclick={connect} disabled={linking}>
        {linking ? 'Waiting for Spotify…' : 'Link Spotify'}
      </button>
      {#if link && !link.opened}
        <div class="manual">
          <p class="hint">Your browser did not open. Copy this link into a browser:</p>
          <input readonly value={link.authorize_url} />
          <button class="ghost" onclick={copyLink}>Copy link</button>
        </div>
      {/if}
    </div>
  {:else if status}
    <p class="hint">
      Connected{status.display_name ? ` as ${status.display_name}` : ''}. Select the playlists you
      want to import.
    </p>

    <div class="section-head">
      <p class="label">Your playlists</p>
      <div class="list-actions">
        {#if playlists.length > 0}
          <button class="ghost small" onclick={selectAll}>
            {selected.size === playlists.length ? 'Clear' : 'Select all'}
          </button>
        {/if}
        {#if nextOffset !== null}
          <button class="ghost small" onclick={() => loadPlaylists(nextOffset ?? 0)}
            >Load more</button
          >
        {/if}
      </div>
    </div>

    {#if playlists.length === 0}
      <p class="hint">No Spotify playlists found on this account.</p>
    {:else}
      <ul class="playlists">
        {#each playlists as playlist (playlist.id)}
          <li>
            <label class="playlist-row">
              <input
                class="pick"
                type="checkbox"
                checked={selected.has(playlist.id)}
                onchange={() => toggle(playlist.id)}
                aria-label={`Select ${playlist.name}`}
              />
              <span class="thumb">
                {#if playlist.image}
                  <Cover
                    kind="remote"
                    url={playlist.image}
                    size={128}
                    alt={playlist.name}
                    radius="7px"
                  />
                {:else}
                  <span class="art small"><Music size={16} /></span>
                {/if}
              </span>
              <span class="meta">
                <span class="title">{playlist.name}</span>
                <span class="sub">
                  {playlist.owner ? `${playlist.owner} · ` : ''}{playlist.track_count ?? 0} tracks
                </span>
              </span>
            </label>
          </li>
        {/each}
      </ul>
    {/if}
    <div class="footer">
      <p class="hint">
        Selected playlists stay linked to Spotify and sync automatically. Their tracks are matched
        and downloaded in the background.
      </p>
      <button class="primary" onclick={importSelected} disabled={selected.size === 0 || importing}>
        {importing ? 'Queueing…' : `Import selected (${selected.size})`}
      </button>
    </div>
  {/if}

  {#if error}
    <p class="error">{error}</p>
  {/if}
</dialog>

<style>
  .dialog {
    position: fixed;
    inset: 0;
    margin: auto;
    width: min(620px, 94vw);
    max-height: min(
      760px,
      calc(100dvh - env(safe-area-inset-top) - env(safe-area-inset-bottom) - 24px)
    );
    overflow: auto;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    padding: max(20px, env(safe-area-inset-top)) max(20px, env(safe-area-inset-right))
      max(20px, env(safe-area-inset-bottom)) max(20px, env(safe-area-inset-left));
    color: var(--text);
    background: var(--surface-1);
    box-shadow: var(--shadow-2);
  }
  .dialog::backdrop {
    background: rgb(0 0 0 / 0.55);
    backdrop-filter: blur(4px);
  }
  .head {
    display: flex;
    justify-content: space-between;
    align-items: start;
    gap: 12px;
    margin-bottom: 14px;
  }
  .eyebrow {
    margin: 0 0 3px;
    font-size: 10px;
    letter-spacing: 0.16em;
    text-transform: uppercase;
    color: var(--accent);
  }
  h3 {
    margin: 0;
    font-family: var(--font-serif);
    font-size: 23px;
    font-weight: 400;
  }
  .icon {
    background: none;
    border: 0;
    color: var(--text-muted);
    cursor: pointer;
  }
  .hint {
    margin: 0;
    color: var(--text-faint);
    font-size: 12.5px;
    line-height: 1.55;
  }
  code {
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 11.5px;
    color: var(--text-muted);
  }
  .loading {
    display: grid;
    place-items: center;
    padding: 28px;
  }
  .link-panel {
    display: grid;
    gap: 14px;
  }
  .manual {
    display: grid;
    gap: 8px;
    padding: 12px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--surface-2);
  }
  .manual input {
    padding: 9px 10px;
    border-radius: 7px;
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text);
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 10.5px;
  }
  .art {
    width: 46px;
    height: 46px;
    border-radius: 9px;
    display: grid;
    place-items: center;
    background: var(--accent-soft);
    color: var(--accent);
    flex: none;
  }
  .art.small {
    width: 100%;
    height: 100%;
    border-radius: 7px;
  }
  .thumb {
    width: 40px;
    height: 40px;
    flex: none;
    border-radius: 7px;
    overflow: hidden;
  }
  .meta {
    display: block;
    min-width: 0;
    flex: 1;
  }
  .meta .title {
    display: block;
    margin: 0;
    font-size: 13.5px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .meta .sub {
    display: block;
    margin: 2px 0 0;
    color: var(--text-faint);
    font-size: 11.5px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin: 18px 0 8px;
  }
  .label {
    margin: 0;
    font-size: 10px;
    letter-spacing: 0.14em;
    text-transform: uppercase;
    color: var(--text-faint);
  }
  .list-actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .pick {
    width: 17px;
    height: 17px;
    accent-color: var(--accent);
    flex: none;
  }
  .playlists {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 6px;
  }
  .playlists li {
    border-radius: 10px;
    border: 1px solid transparent;
  }
  .playlist-row {
    display: flex;
    align-items: center;
    gap: 11px;
    padding: 8px;
    border-radius: 10px;
    cursor: pointer;
    user-select: none;
  }
  .playlists li:hover {
    background: var(--surface-2);
    border-color: var(--border);
  }
  .playlist-row:has(.pick:focus-visible) {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
  .primary,
  .ghost {
    font: inherit;
    cursor: pointer;
  }
  .primary {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding: 9px 16px;
    border: 0;
    border-radius: 999px;
    background: var(--accent);
    color: var(--accent-contrast);
    font-weight: 600;
    font-size: 12.5px;
  }
  .primary:disabled,
  .ghost:disabled {
    opacity: 0.55;
    cursor: default;
  }
  .ghost {
    padding: 6px 10px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: none;
    color: var(--text-muted);
    font-size: 11.5px;
  }
  .ghost.small {
    padding: 4px 8px;
  }
  .error {
    margin: 12px 0 0;
    padding: 10px 12px;
    border-radius: 9px;
    background: color-mix(in oklab, var(--danger) 14%, transparent);
    color: var(--danger);
    font-size: 12px;
    line-height: 1.5;
  }
  .footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    margin-top: 16px;
    flex-wrap: wrap;
  }
</style>
