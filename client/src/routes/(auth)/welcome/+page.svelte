<script lang="ts">
  import { goto } from '$app/navigation';
  import { t } from '$lib/i18n/en';
</script>

<div class="stack">
  <p class="eyebrow">Sonzeer</p>
  <h1 class="editorial">Music, kept whole.</h1>
  <p class="lede">
    Sonzeer connects to your own lossless library. Stream gapless FLAC, preview new finds, and keep
    everything on the server you control.
  </p>
  <ul class="points">
    <li><span>01</span> Point it at a Sonzeer server</li>
    <li><span>02</span> Sign in with your account</li>
    <li><span>03</span> Play instantly, no downloads</li>
  </ul>
  <button class="primary" onclick={() => goto('/connect')}>{t('auth.addServer')}</button>
</div>

<style>
  .stack {
    display: grid;
    gap: 18px;
  }
  .eyebrow {
    margin: 0;
    text-transform: uppercase;
    letter-spacing: 0.18em;
    font-size: 11px;
    color: var(--accent);
  }
  h1 {
    margin: 0;
    font-size: clamp(34px, 6vw, 52px);
    line-height: 1.02;
  }
  .lede {
    margin: 0;
    color: var(--text-muted);
    max-width: 42ch;
  }
  .points {
    list-style: none;
    margin: 6px 0;
    padding: 0;
    display: grid;
    gap: 12px;
  }
  .points li {
    display: flex;
    gap: 14px;
    align-items: baseline;
    color: var(--text-muted);
  }
  .points span {
    font-variant-numeric: tabular-nums;
    color: var(--text-faint);
    font-size: 12px;
  }
  .primary {
    justify-self: start;
    padding: 12px 22px;
    border-radius: 999px;
    background: var(--accent);
    color: var(--accent-contrast);
    border: 0;
    font-weight: 600;
    cursor: pointer;
  }
  .primary:hover {
    background: var(--accent-strong);
  }
</style>
