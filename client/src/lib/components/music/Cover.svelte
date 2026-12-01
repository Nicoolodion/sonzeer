<script lang="ts">
  import { core, isTauri } from '$lib/api/client';

  let {
    kind,
    id,
    url,
    size = 256,
    alt = '',
    radius = 'var(--radius-md)'
  }: {
    kind: 'track' | 'album' | 'artist' | 'playlist' | 'remote';
    id?: string | null;
    url?: string | null;
    size?: 128 | 256 | 512 | 1024;
    alt?: string;
    radius?: string;
  } = $props();

  let src = $state<string | null>(null);
  let failed = $state(false);

  $effect(() => {
    let cancelled = false;
    const currentKind = kind;
    const currentId = id;
    const currentUrl = url;
    failed = false;
    if (!isTauri() || (!currentId && !currentUrl)) {
      src = null;
      return;
    }
    void (async () => {
      try {
        const info = await core.cover(
          currentKind,
          currentId ?? undefined,
          currentUrl ?? undefined,
          size
        );
        const { convertFileSrc } = await import('@tauri-apps/api/core');
        if (!cancelled) src = convertFileSrc(info.path);
      } catch {
        if (!cancelled) {
          src = null;
          failed = true;
        }
      }
    })();
    return () => {
      cancelled = true;
    };
  });
</script>

<div class="cover" style={`border-radius:${radius}; aspect-ratio:1`}>
  {#if src}
    <img {src} {alt} loading="lazy" decoding="async" />
  {:else}
    <div class="fallback" aria-hidden="true">
      <span>{failed ? '♪' : ''}</span>
    </div>
  {/if}
</div>

<style>
  .cover {
    position: relative;
    overflow: hidden;
    background: var(--surface-2);
    width: 100%;
    isolation: isolate;
  }
  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .fallback {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    background:
      radial-gradient(
        120% 120% at 20% 0%,
        color-mix(in oklab, var(--accent) 20%, transparent),
        transparent 60%
      ),
      var(--surface-2);
    color: var(--text-faint);
    font-family: var(--font-serif);
    font-size: 28px;
  }
</style>
