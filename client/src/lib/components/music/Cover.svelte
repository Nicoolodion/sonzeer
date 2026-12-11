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

  let container = $state<HTMLDivElement | null>(null);
  let visible = $state(false);
  let src = $state<string | null>(null);
  let srcFor = $state<string | null>(null);
  let failed = $state(false);
  const currentKey = $derived(`${kind}:${id ?? ''}:${url ?? ''}:${size}`);
  // Non-reactive: only used to skip duplicate IPC calls for the same art.
  let loadedKey: string | null = null;
  let requestId = 0;

  $effect(() => {
    const node = container;
    if (!node) return;
    if (typeof IntersectionObserver === 'undefined') {
      visible = true;
      return;
    }
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) {
          visible = true;
          observer.disconnect();
        }
      },
      { rootMargin: '400px 0px' }
    );
    observer.observe(node);
    return () => observer.disconnect();
  });

  $effect(() => {
    const currentKind = kind;
    const currentId = id;
    const currentUrl = url;
    const currentSize = size;
    const key = currentKey;

    failed = false;
    if (!visible || !isTauri() || (!currentId && !currentUrl)) {
      src = null;
      srcFor = null;
      loadedKey = null;
      return;
    }
    if (loadedKey === key) {
      srcFor = key;
      return;
    }

    // Drop the previous image immediately so stale art never flashes while
    // the new request is in flight.
    src = null;
    srcFor = null;
    loadedKey = null;
    const request = ++requestId;

    void (async () => {
      try {
        const info = await core.cover(
          currentKind,
          currentId ?? undefined,
          currentUrl ?? undefined,
          currentSize
        );
        const { convertFileSrc } = await import('@tauri-apps/api/core');
        if (request !== requestId) return;
        loadedKey = key;
        srcFor = key;
        src = convertFileSrc(info.path);
      } catch {
        if (request !== requestId) return;
        src = null;
        srcFor = null;
        failed = true;
      }
    })();

    return () => {
      if (request === requestId) requestId++;
    };
  });
</script>

<div class="cover" bind:this={container} style={`border-radius:${radius}; aspect-ratio:1`}>
  {#if src && srcFor === currentKey}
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
