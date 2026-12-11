<script lang="ts">
  import { goto } from '$app/navigation';
  import { profile } from '$lib/stores/profile.svelte';
  let { children } = $props();

  $effect(() => {
    if (profile.authenticated) void goto('/');
  });
</script>

<div class="auth-shell">
  <div class="auth-ambient" aria-hidden="true"></div>
  <header class="auth-brand">
    <span class="mark">S</span>
    <div>
      <p class="wordmark">Sonzeer</p>
      <p class="tagline">Your music, kept lossless.</p>
    </div>
  </header>
  <main class="auth-card panel">
    {@render children()}
  </main>
  <footer class="auth-foot">Sonzeer 0.1 · music stays on your server</footer>
</div>

<style>
  .auth-shell {
    min-height: 100dvh;
    display: grid;
    grid-template-rows: auto 1fr auto;
    justify-items: center;
    padding: calc(24px + env(safe-area-inset-top)) max(20px, env(safe-area-inset-right))
      calc(20px + env(safe-area-inset-bottom)) max(20px, env(safe-area-inset-left));
    position: relative;
    overflow: hidden;
  }
  .auth-ambient {
    position: fixed;
    inset: -20%;
    background:
      radial-gradient(
        50% 40% at 30% 20%,
        color-mix(in oklab, var(--accent) 22%, transparent),
        transparent 70%
      ),
      radial-gradient(
        40% 35% at 75% 70%,
        color-mix(in oklab, var(--accent-strong) 12%, transparent),
        transparent 70%
      );
    filter: blur(20px);
    pointer-events: none;
  }
  .auth-brand {
    display: flex;
    gap: 14px;
    align-items: center;
    z-index: 1;
    align-self: start;
  }
  .mark {
    display: grid;
    place-items: center;
    width: 46px;
    height: 46px;
    border-radius: 14px;
    background: var(--surface-1);
    border: 1px solid var(--border-strong);
    font-family: var(--font-serif);
    font-size: 26px;
    color: var(--accent);
  }
  .wordmark {
    margin: 0;
    font-family: var(--font-serif);
    font-size: 24px;
    letter-spacing: -0.01em;
  }
  .tagline {
    margin: 2px 0 0;
    color: var(--text-muted);
    font-size: 13px;
  }
  .auth-card {
    z-index: 1;
    align-self: center;
    width: min(520px, 100%);
    border-radius: var(--radius-xl);
    padding: clamp(22px, 4vw, 40px);
    box-shadow: var(--shadow-2);
  }
  .auth-foot {
    z-index: 1;
    color: var(--text-faint);
    font-size: 12px;
    align-self: end;
  }
</style>
