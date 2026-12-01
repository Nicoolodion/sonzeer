<script lang="ts">
  import { goto } from '$app/navigation';
  import { auth } from '$lib/api/client';
  import { errorMessage } from '$lib/api/errors';
  import { t } from '$lib/i18n/en';
  import { onboarding } from '$lib/stores/onboarding.svelte';

  let baseUrl = $state(onboarding.baseUrl);
  let password = $state(onboarding.instancePassword);
  let remember = $state(onboarding.remember);
  let busy = $state(false);
  let error = $state<string | null>(null);

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    error = null;
    busy = true;
    try {
      const server = await auth.connect(baseUrl, password || null);
      if (!server.password_ok) {
        error = 'That server password is not correct.';
        return;
      }
      onboarding.baseUrl = baseUrl.trim();
      onboarding.instancePassword = password;
      onboarding.remember = remember;
      onboarding.server = server;
      await goto(server.registration_enabled ? '/login' : '/login');
    } catch (cause) {
      error = errorMessage(cause);
    } finally {
      busy = false;
    }
  }
</script>

<div class="stack">
  <p class="eyebrow">Step 1 of 2</p>
  <h2 class="editorial">Connect a server</h2>
  <p class="muted">
    Use the address of your Sonzeer instance. HTTPS is required unless it is on your network.
  </p>

  <form onsubmit={submit} class="form">
    <label>
      <span>{t('auth.serverUrl')}</span>
      <input
        bind:value={baseUrl}
        placeholder="https://music.example.com"
        autocomplete="url"
        required
      />
    </label>
    <label>
      <span>{t('auth.instancePassword')}</span>
      <input
        bind:value={password}
        type="password"
        placeholder="Leave empty if the server has none"
        autocomplete="off"
      />
    </label>
    <label class="check">
      <input type="checkbox" bind:checked={remember} />
      <span>{t('auth.remember')}</span>
    </label>

    {#if error}<p class="error" role="alert">{error}</p>{/if}

    <div class="actions">
      <button type="button" class="ghost" onclick={() => goto('/welcome')}>Back</button>
      <button type="submit" class="primary" disabled={busy}>
        {busy ? t('auth.connecting') : 'Continue'}
      </button>
    </div>
  </form>
</div>

<style>
  .stack {
    display: grid;
    gap: 14px;
  }
  .eyebrow {
    margin: 0;
    text-transform: uppercase;
    letter-spacing: 0.18em;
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
  .check {
    grid-template-columns: auto 1fr;
    align-items: center;
    gap: 10px;
  }
  .check input {
    width: 18px;
    height: 18px;
    accent-color: var(--accent);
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
    margin-top: 4px;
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
</style>
