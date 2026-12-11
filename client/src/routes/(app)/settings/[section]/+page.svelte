<script lang="ts">
  import { page } from '$app/state';
  import { goto } from '$app/navigation';
  import { onDestroy } from 'svelte';
  import { useQueryClient } from '@tanstack/svelte-query';
  import { toast } from 'svelte-sonner';

  import {
    auth,
    core,
    player as playerApi,
    profiles as profilesApi,
    spotify
  } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import type {
    CacheStats,
    Diagnostics,
    Preferences,
    Profile,
    SpotifyStatus
  } from '$lib/api/types';
  import { formatBytes } from '$lib/audio/format';
  import { savePreferences, signOut, switchProfile } from '$lib/app';
  import { profile } from '$lib/stores/profile.svelte';
  import { startSpotifyLink, watchSpotifyLink } from '$lib/spotify';
  import { ui } from '$lib/stores/ui.svelte';
  import Button from '$lib/components/primitives/Button.svelte';

  const section = $derived(page.params.section ?? 'appearance');
  const queryClient = useQueryClient();
  const sections = [
    { id: 'profiles', label: 'Servers' },
    { id: 'appearance', label: 'Appearance' },
    { id: 'playback', label: 'Playback' },
    { id: 'cache', label: 'Cache' },
    { id: 'account', label: 'Account' },
    { id: 'spotify', label: 'Spotify' },
    { id: 'about', label: 'About' }
  ];

  let prefs = $state<Preferences | null>(null);
  let fadeMs = $state(0);
  let stats = $state<CacheStats | null>(null);
  let diagnostics = $state<Diagnostics | null>(null);
  let servers = $state<Profile[]>([]);
  let sessions = $state<Array<Record<string, unknown>>>([]);
  let spotifyStatus = $state<SpotifyStatus | null>(null);
  let spotifyManualLink = $state<string | null>(null);
  let stopSpotifyWatch: (() => void) | null = null;
  let currentPassword = $state('');
  let newPassword = $state('');
  let busy = $state(false);

  onDestroy(() => stopSpotifyWatch?.());

  let loadedSection = '';
  let loadSeq = 0;
  $effect(() => {
    if (loadedSection !== section) {
      loadedSection = section;
      void load();
    }
  });

  async function load() {
    const seq = ++loadSeq;
    const target = section;
    try {
      const nextPrefs = await core.prefs();
      if (seq !== loadSeq) return;
      prefs = nextPrefs;
      fadeMs = nextPrefs.crossfade_ms ?? 0;
      if (target === 'profiles') {
        const list = await profilesApi.list();
        if (seq !== loadSeq) return;
        servers = list.items;
      }
      if (target === 'cache') {
        const nextStats = await core.cacheStats();
        if (seq !== loadSeq) return;
        stats = nextStats;
      }
      if (target === 'about') {
        const nextDiagnostics = await core.diagnostics();
        if (seq !== loadSeq) return;
        diagnostics = nextDiagnostics;
      }
      if (target === 'spotify') {
        const status = await spotify.status().catch(() => null);
        if (seq !== loadSeq) return;
        spotifyStatus = status;
      }
      if (target === 'account') {
        try {
          const { apiRequest } = await import('$lib/api/client');
          const response = await apiRequest<{ items: Array<Record<string, unknown>> }>(
            'GET',
            '/api/v1/auth/sessions'
          );
          if (seq !== loadSeq) return;
          sessions = response.body.items ?? [];
        } catch {
          if (seq === loadSeq) sessions = [];
        }
      }
    } catch (error) {
      if (seq === loadSeq) toast.error(errorMessage(error));
    }
  }

  async function patch(patchValue: Partial<Preferences>) {
    try {
      await savePreferences(patchValue);
      prefs = await core.prefs();
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function setQuality(quality: Preferences['quality']) {
    try {
      await patch({ quality });
      await playerApi.setQuality(quality);
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function setFade(value: number) {
    const next = Math.max(0, Math.min(6000, Math.round(value / 250) * 250));
    fadeMs = next;
    try {
      await patch({ crossfade_ms: next });
      await playerApi.setFade(next);
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function onSwitchProfile(id: string) {
    try {
      await switchProfile(id);
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function onSignOut() {
    try {
      await signOut(queryClient);
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function clearCovers() {
    try {
      await core.clearCovers();
      stats = await core.cacheStats();
      toast.success('Cover cache cleared');
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function checkSession() {
    try {
      const { apiRequest } = await import('$lib/api/client');
      await apiRequest('GET', '/api/v1/auth/me');
      toast.success('Session is valid');
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function removeServer(id: string) {
    if (!confirm('Remove this server? Cached data for it is deleted.')) return;
    try {
      await profilesApi.remove(id);
      await load();
      toast.success('Server removed');
      if (!profile.authenticated) await goto('/welcome');
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function changePassword(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    try {
      await auth.changePassword(currentPassword, newPassword);
      toast.success('Password changed. Sign in again.');
      await goto('/login');
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      busy = false;
    }
  }

  async function connectSpotify() {
    try {
      const authorize = await startSpotifyLink();
      spotifyManualLink = authorize.opened ? null : authorize.authorize_url;
      if (authorize.opened) toast.info('Complete Spotify linking in your browser');
      stopSpotifyWatch?.();
      stopSpotifyWatch = watchSpotifyLink(
        authorize.expires_in,
        (status) => {
          spotifyStatus = status;
          spotifyManualLink = null;
          toast.success('Spotify connected');
        },
        () => toast.error('Spotify linking timed out')
      );
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }

  async function copySpotifyLink() {
    if (!spotifyManualLink) return;
    await navigator.clipboard.writeText(spotifyManualLink).catch(() => {});
    toast.success('Link copied');
  }

  async function disconnectSpotify() {
    try {
      await spotify.disconnect();
      spotifyStatus = await spotify.status().catch(() => null);
      toast.success('Spotify disconnected');
    } catch (error) {
      toast.error(errorMessage(error));
    }
  }
</script>

<div class="settings">
  <aside class="menu">
    <p class="eyebrow">Settings</p>
    {#each sections as item (item.id)}
      <a href={`/settings/${item.id}`} class:active={section === item.id}>{item.label}</a>
    {/each}
  </aside>

  <section class="panel-area">
    {#if section === 'profiles'}
      <h2 class="editorial">Servers</h2>
      <ul class="list">
        {#each servers as server (server.id)}
          <li>
            <div>
              <p class="title">
                {server.server_name}
                {#if server.id === profile.profile?.id}<span class="badge">active</span>{/if}
              </p>
              <p class="sub">{server.base_url} · {server.user?.username ?? 'signed out'}</p>
            </div>
            <div class="row">
              {#if server.id !== profile.profile?.id}
                <Button variant="ghost" size="sm" onclick={() => onSwitchProfile(server.id)}
                  >Switch</Button
                >
              {/if}
              <Button variant="danger" size="sm" onclick={() => removeServer(server.id)}
                >Remove</Button
              >
            </div>
          </li>
        {/each}
      </ul>
      <Button onclick={() => goto('/connect')}>Add another server</Button>
    {:else if section === 'appearance'}
      <h2 class="editorial">Appearance</h2>
      <div class="group">
        <p class="label">Theme</p>
        <div class="chips">
          {#each [['system', 'System'], ['light', 'Light'], ['dark', 'Dark']] as [value, label] (value)}
            <button
              class="chip"
              class:on={ui.theme === value}
              onclick={() => {
                ui.setTheme(value as 'system' | 'light' | 'dark');
                void patch({ theme: value as Preferences['theme'] });
              }}>{label}</button
            >
          {/each}
        </div>
        <p class="hint">
          System follows the OS theme; bare Linux installs without one fall back to dark.
        </p>
      </div>
      <div class="group">
        <p class="label">Motion</p>
        <div class="chips">
          {#each [['system', 'System'], ['full', 'Full'], ['reduced', 'Reduced']] as [value, label] (value)}
            <button
              class="chip"
              class:on={ui.motion === value}
              onclick={() => {
                ui.setMotion(value as 'system' | 'full' | 'reduced');
                void patch({ motion: value as Preferences['motion'] });
              }}>{label}</button
            >
          {/each}
        </div>
        <p class="hint">
          Reduced motion disables springs and long transitions; CSS also honours
          prefers-reduced-motion.
        </p>
      </div>
      <div class="group">
        <p class="label">Density</p>
        <div class="chips">
          {#each [['comfortable', 'Comfortable'], ['compact', 'Compact']] as [value, label] (value)}
            <button
              class="chip"
              class:on={ui.density === value}
              onclick={() => {
                ui.setDensity(value as 'comfortable' | 'compact');
                void patch({ density: value as Preferences['density'] });
              }}>{label}</button
            >
          {/each}
        </div>
      </div>
    {:else if section === 'playback'}
      <h2 class="editorial">Playback</h2>
      <div class="group">
        <label class="field">
          <span>Streaming quality</span>
          <select
            value={prefs?.quality ?? 'best'}
            onchange={(event) =>
              void setQuality((event.target as HTMLSelectElement).value as Preferences['quality'])}
          >
            <option value="best">Best available</option>
            <option value="lossless">Lossless</option>
            <option value="hires">Hi-Res</option>
            <option value="cd">CD quality</option>
          </select>
        </label>
        <label class="field">
          <span>
            Track transition
            <span class="value">{fadeMs === 0 ? 'Off' : `${(fadeMs / 1000).toFixed(2)} s`}</span>
          </span>
          <input
            type="range"
            min="0"
            max="6000"
            step="250"
            value={fadeMs}
            oninput={(event) => (fadeMs = Number((event.target as HTMLInputElement).value))}
            onchange={(event) => void setFade(Number((event.target as HTMLInputElement).value))}
          />
        </label>
        <label class="toggle">
          <input
            type="checkbox"
            checked={prefs?.gapless ?? true}
            onchange={(event) => patch({ gapless: (event.target as HTMLInputElement).checked })}
          />
          <span>Gapless playback</span>
        </label>
        <label class="toggle">
          <input
            type="checkbox"
            checked={prefs?.scrobble ?? true}
            onchange={(event) => patch({ scrobble: (event.target as HTMLInputElement).checked })}
          />
          <span>Record play history (library tracks only)</span>
        </label>
        <p class="hint">
          Track transition fades out the ending track and fades in the next one (0–6 s). Non-native
          sample rates are resampled to the output device. Previews play in full but are never
          scrobbled.
        </p>
      </div>
    {:else if section === 'cache'}
      <h2 class="editorial">Cache</h2>
      <div class="group">
        <p class="stat">
          Cover cache: <strong>{formatBytes(stats?.covers_bytes ?? 0)}</strong> of {formatBytes(
            stats?.covers_limit_bytes ?? 0
          )}
        </p>
        <p class="hint mono">{stats?.covers_path ?? ''}</p>
        <label class="field">
          <span>Cover cache limit</span>
          <select
            value={String(prefs?.cover_cache_bytes ?? 536870912)}
            onchange={(event) =>
              patch({ cover_cache_bytes: Number((event.target as HTMLSelectElement).value) })}
          >
            <option value="268435456">256 MB</option>
            <option value="536870912">512 MB</option>
            <option value="1073741824">1 GB</option>
            <option value="2147483648">2 GB</option>
          </select>
        </label>
        <div class="row">
          <Button variant="ghost" onclick={clearCovers}>Clear covers</Button>
          <Button variant="ghost" onclick={checkSession}>Check session</Button>
        </div>
        <p class="hint">
          There are no downloads. Playback buffers in memory; this cache only stores cover art.
        </p>
      </div>
    {:else if section === 'account'}
      <h2 class="editorial">Account</h2>
      <div class="group">
        <p class="stat">
          {profile.user?.display_name} <span class="sub">({profile.user?.username})</span>
        </p>
        <p class="hint">{profile.user?.email ?? 'No email set'} · role {profile.user?.role}</p>
      </div>
      <form class="group" onsubmit={changePassword}>
        <p class="label">Change password</p>
        <input
          bind:value={currentPassword}
          type="password"
          placeholder="Current password"
          autocomplete="current-password"
        />
        <input
          bind:value={newPassword}
          type="password"
          placeholder="New password"
          autocomplete="new-password"
        />
        <Button type="submit" disabled={busy}>Change password</Button>
        <p class="hint">Changing the password signs out every device, including this one.</p>
      </form>
      <div class="group">
        <p class="label">Active sessions</p>
        {#if sessions.length === 0}
          <p class="hint">No session list available.</p>
        {:else}
          <ul class="list">
            {#each sessions as session (String(session.id))}
              <li>
                <span class="sub">{String(session.label ?? session.created_at ?? 'Session')}</span>
              </li>
            {/each}
          </ul>
        {/if}
      </div>
      <Button variant="danger" onclick={onSignOut}>Sign out</Button>
    {:else if section === 'spotify'}
      <h2 class="editorial">Spotify</h2>
      <div class="group">
        {#if spotifyStatus?.configured === false}
          <p class="hint">
            Spotify is not configured on the server. Set
            <code class="mono">SONZEER_SPOTIFY_CLIENT_ID</code> and
            <code class="mono">SONZEER_SPOTIFY_CLIENT_SECRET</code> in the server environment and restart
            it.
          </p>
        {:else if spotifyStatus?.linked}
          <p class="stat">
            Connected{spotifyStatus.display_name ? ` as ${spotifyStatus.display_name}` : ''}
          </p>
          <div class="row">
            <Button variant="ghost" onclick={() => goto('/admin/spotify')}>Sync issues</Button>
            <Button variant="danger" onclick={disconnectSpotify}>Disconnect</Button>
          </div>
        {:else}
          <p class="hint">
            Link Spotify to choose which playlists to import and mirror changes. Sonzeer opens the
            browser and waits for the server callback.
          </p>
          <Button onclick={connectSpotify}>Link Spotify</Button>
          {#if spotifyManualLink}
            <p class="hint">
              Your browser did not open. Copy this link into a browser to finish linking:
            </p>
            <input readonly value={spotifyManualLink} />
            <div class="row">
              <Button variant="ghost" onclick={copySpotifyLink}>Copy link</Button>
              <a class="hint" href={spotifyManualLink} target="_blank" rel="noreferrer"
                >Try opening the link</a
              >
            </div>
          {/if}
        {/if}
      </div>
    {:else if section === 'about'}
      <h2 class="editorial">About</h2>
      <div class="group">
        <p class="stat">Sonzeer client {diagnostics?.info.version ?? ''}</p>
        <p class="hint">
          Tauri {diagnostics?.info.tauri_version} · {diagnostics?.info.platform}/{diagnostics?.info
            .arch}
        </p>
        <p class="hint">
          Server: {diagnostics?.server_url ?? 'none'}
          {diagnostics?.server_version ? `v${diagnostics.server_version}` : ''}
        </p>
        <p class="hint">Desktop media: {diagnostics?.media_backend ?? 'unknown'}</p>
        <p class="hint mono">Logs: {diagnostics?.info.logs_dir ?? ''}</p>
        <p class="hint mono">Config: {diagnostics?.info.config_dir ?? ''}</p>
      </div>
      <div class="group">
        <p class="label">Licenses</p>
        <p class="hint">
          Geist and Instrument Serif are bundled under the SIL Open Font License. Rust and
          JavaScript dependencies are listed in the build manifest.
        </p>
      </div>
    {/if}
  </section>
</div>

<style>
  .settings {
    display: grid;
    grid-template-columns: 196px minmax(0, 1fr);
    gap: 32px;
    max-width: 920px;
    margin: 0 auto;
    padding-top: 22px;
  }
  .menu {
    display: flex;
    flex-direction: column;
    gap: 2px;
    align-self: start;
    position: sticky;
    top: 12px;
  }
  .eyebrow {
    margin: 0 0 10px;
    font-size: 10px;
    letter-spacing: 0.18em;
    text-transform: uppercase;
    color: var(--text-faint);
  }
  .menu a {
    padding: 9px 12px;
    border-radius: 9px;
    color: var(--text-muted);
    font-size: 13.5px;
    text-decoration: none;
    transition: background var(--motion-fast) var(--ease-out-soft);
  }
  .menu a:hover {
    background: var(--surface-2);
    color: var(--text);
  }
  .menu a.active {
    background: var(--accent-soft);
    color: var(--accent);
  }
  .panel-area {
    display: grid;
    gap: 16px;
    min-width: 0;
  }
  .panel-area h2 {
    margin: 0 0 2px;
    font-size: 30px;
    font-weight: 400;
  }
  .group {
    display: grid;
    gap: 12px;
    padding: 18px;
    border-radius: var(--radius-md);
    border: 1px solid var(--border);
    background: var(--surface-1);
  }
  .label {
    margin: 0;
    font-size: 10.5px;
    letter-spacing: 0.14em;
    text-transform: uppercase;
    color: var(--text-faint);
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 7px;
  }
  .chip {
    padding: 7px 14px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--surface-2);
    color: var(--text-muted);
    font: inherit;
    font-size: 12.5px;
    cursor: pointer;
  }
  .chip:hover {
    color: var(--text);
    border-color: var(--border-strong);
  }
  .chip.on {
    background: var(--accent-soft);
    border-color: transparent;
    color: var(--accent);
  }
  .field {
    display: grid;
    gap: 6px;
    font-size: 12.5px;
    color: var(--text-muted);
  }
  .field select,
  .group > input {
    padding: 10px 12px;
    border-radius: 9px;
    border: 1px solid var(--border);
    background: var(--surface-2);
    color: var(--text);
    font: inherit;
    outline: none;
  }
  .field select:focus,
  .group > input:focus {
    border-color: var(--accent);
  }
  .field .value {
    color: var(--text);
    font-variant-numeric: tabular-nums;
  }
  .field input[type='range'] {
    width: 100%;
    accent-color: var(--accent);
  }
  .toggle {
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: 13px;
    color: var(--text);
  }
  .toggle input {
    width: 17px;
    height: 17px;
    accent-color: var(--accent);
  }
  .stat {
    margin: 0;
    font-size: 14px;
    color: var(--text);
  }
  .stat strong {
    color: var(--accent);
    font-weight: 600;
  }
  .list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 8px;
  }
  .list li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    padding: 12px 14px;
    border-radius: 10px;
    border: 1px solid var(--border);
    background: var(--surface-2);
  }
  .list .title {
    margin: 0;
    font-size: 13.5px;
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .list .sub,
  .sub {
    margin: 2px 0 0;
    font-size: 11.5px;
    color: var(--text-faint);
    overflow-wrap: anywhere;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .badge {
    padding: 1px 7px;
    border-radius: 999px;
    background: var(--accent-soft);
    color: var(--accent);
    font-size: 9.5px;
    letter-spacing: 0.08em;
    text-transform: uppercase;
  }
  .hint {
    margin: 0;
    color: var(--text-faint);
    font-size: 11.5px;
    line-height: 1.5;
  }
  .mono {
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    overflow-wrap: anywhere;
  }
  @media (max-width: 760px) {
    .settings {
      grid-template-columns: 1fr;
      gap: 18px;
      padding-top: 8px;
    }
    .menu {
      position: static;
      flex-direction: row;
      flex-wrap: wrap;
      gap: 4px;
    }
    .eyebrow {
      width: 100%;
      margin-bottom: 4px;
    }
    .panel-area h2 {
      font-size: 26px;
    }
  }
</style>
