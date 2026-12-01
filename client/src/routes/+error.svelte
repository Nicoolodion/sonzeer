<script lang="ts">
  import { page } from '$app/state';
</script>

<div class="error">
  <p class="code">{page.status}</p>
  <h1 class="editorial">{page.error?.message ?? 'Something went wrong'}</h1>
  <a class="back" href="/">Back to home</a>
</div>

<style>
  .error {
    min-height: 80dvh;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 10px;
    text-align: center;
    padding: 40px;
  }
  .code {
    margin: 0;
    font-size: 12px;
    letter-spacing: 0.2em;
    color: var(--accent);
  }
  h1 {
    margin: 0;
    font-size: clamp(26px, 5vw, 40px);
  }
  .back {
    margin-top: 8px;
    color: var(--text-muted);
    border-bottom: 1px solid var(--border);
    padding-bottom: 2px;
  }
  .back:hover {
    color: var(--accent);
  }
</style>
