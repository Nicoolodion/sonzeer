<script lang="ts">
  import { goto } from '$app/navigation';
  import { auth } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { t } from '$lib/i18n/en';
  import { onboarding } from '$lib/stores/onboarding.svelte';
  import { profile } from '$lib/stores/profile.svelte';

  let username = $state('');
  let password = $state('');
  let busy = $state(false);
  let error = $state<string | null>(null);

  const server = onboarding.server;
  const baseUrl = $derived(onboarding.baseUrl || profile.profile?.base_url || '');

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (!baseUrl) {
      await goto('/connect');
      return;
    }
    error = null;
    busy = true;
    try {
      const view = await auth.login({
        baseUrl,
        username,
        password,
        instancePassword: onboarding.instancePassword || null,
        rememberPassword: onboarding.remember,
        serverName: server?.server_name ?? null,
        serverVersion: server?.version ?? null
      });
      profile.apply(view);
      if (view.authenticated) {
        onboarding.reset();
        await goto('/');
      } else {
        error = view.error?.detail || 'Sign-in did not complete.';
      }
    } catch (cause) {
      error = errorMessage(cause);
    } finally {
      busy = false;
    }
  }
</script>

<div class="stack">
  <p class="eyebrow">
    {server?.server_name ?? profile.profile?.server_name ?? 'Sonzeer'} · {server?.version ??
      profile.profile?.server_version ??
      ''}
  </p>
  <h2 class="editorial">{t('auth.login')}</h2>
  <p class="muted">Sign in to {baseUrl || 'your server'}.</p>

  <form onsubmit={submit} class="form">
    <label>
      <span>{t('auth.username')}</span>
      <input bind:value={username} autocomplete="username" required />
    </label>
    <label>
      <span>{t('auth.password')}</span>
      <input bind:value={password} type="password" autocomplete="current-password" required />
    </label>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <div class="actions">
      <button type="button" class="ghost" onclick={() => goto('/connect')}>Change server</button>
      <button type="submit" class="primary" disabled={busy}
        >{busy ? 'Signing in…' : t('auth.login')}</button
      >
    </div>
  </form>

  {#if server?.registration_enabled}
    <p class="alt">New here? <a href="/register">Create an account</a></p>
  {/if}
</div>

<style>
  .stack {
    display: grid;
    gap: 14px;
  }
  .eyebrow {
    margin: 0;
    text-transform: uppercase;
    letter-spacing: 0.16em;
    font-size: 11px;
    color: var(--accent);
  }
  h2 {
    margin: 0;
    font-size: 32px;
  }
  .muted {
    margin: 0;
    color: var(--text-muted);
    font-size: 14px;
  }
  .form {
    display: grid;
    gap: 16px;
    margin-top: 8px;
  }
  label {
    display: grid;
    gap: 6px;
    font-size: 13px;
    color: var(--text-muted);
  }
  input {
    width: 100%;
    padding: 11px 13px;
    border-radius: 10px;
    border: 1px solid var(--border);
    background: var(--surface-2);
    color: var(--text);
    font: inherit;
  }
  input:focus {
    border-color: var(--accent);
    outline: none;
  }
  .error {
    margin: 0;
    color: var(--danger);
    font-size: 13px;
  }
  .actions {
    display: flex;
    justify-content: space-between;
    gap: 12px;
  }
  .primary {
    padding: 11px 22px;
    border-radius: 999px;
    border: 0;
    cursor: pointer;
    background: var(--accent);
    color: var(--accent-contrast);
    font-weight: 600;
  }
  .primary:disabled {
    opacity: 0.6;
    cursor: progress;
  }
  .ghost {
    background: none;
    border: 0;
    color: var(--text-muted);
    cursor: pointer;
  }
  .alt {
    margin: 2px 0 0;
    font-size: 13px;
    color: var(--text-muted);
  }
  .alt a {
    color: var(--accent);
  }
</style>
