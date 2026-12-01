<script lang="ts">
  import { goto } from '$app/navigation';
  import { auth } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { t } from '$lib/i18n/en';
  import { onboarding } from '$lib/stores/onboarding.svelte';
  import { profile } from '$lib/stores/profile.svelte';

  let username = $state('');
  let password = $state('');
  let displayName = $state('');
  let email = $state('');
  let busy = $state(false);
  let error = $state<string | null>(null);

  const server = onboarding.server;
  const baseUrl = onboarding.baseUrl;

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    error = null;
    busy = true;
    try {
      const view = await auth.register({
        baseUrl,
        username,
        password,
        displayName: displayName || null,
        email: email || null,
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
        error = view.error?.detail || 'Registration did not complete.';
      }
    } catch (cause) {
      error = errorMessage(cause);
    } finally {
      busy = false;
    }
  }
</script>

<div class="stack">
  <p class="eyebrow">{server?.server_name ?? 'Sonzeer'}</p>
  <h2 class="editorial">{t('auth.register')}</h2>
  {#if server && !server.registration_enabled}
    <p class="warn">{t('auth.registrationClosed')}</p>
  {:else}
    <form onsubmit={submit} class="form">
      <label
        ><span>{t('auth.username')}</span><input
          bind:value={username}
          required
          autocomplete="username"
        /></label
      >
      <label
        ><span>{t('auth.displayName')}</span><input
          bind:value={displayName}
          autocomplete="name"
        /></label
      >
      <label
        ><span>{t('auth.email')}</span><input
          bind:value={email}
          type="email"
          autocomplete="email"
        /></label
      >
      <label
        ><span>{t('auth.password')}</span><input
          bind:value={password}
          type="password"
          required
          autocomplete="new-password"
        /></label
      >
      {#if error}<p class="error" role="alert">{error}</p>{/if}
      <div class="actions">
        <button type="button" class="ghost" onclick={() => goto('/login')}>I have an account</button
        >
        <button type="submit" class="primary" disabled={busy || !baseUrl}
          >{busy ? 'Creating…' : t('auth.register')}</button
        >
      </div>
    </form>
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
  .form {
    display: grid;
    gap: 14px;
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
  .warn {
    margin: 0;
    color: var(--warning);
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
  .ghost {
    background: none;
    border: 0;
    color: var(--text-muted);
    cursor: pointer;
  }
</style>
