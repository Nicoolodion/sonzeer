<script lang="ts">
  import '../app.css';
  import { QueryClient, onlineManager } from '@tanstack/query-core';
  import { QueryClientProvider } from '@tanstack/svelte-query';
  import { Toaster } from 'svelte-sonner';
  import { onMount } from 'svelte';

  import { normalizeError } from '$lib/api/errors';
  import { initApp } from '$lib/app';
  import { connectivity } from '$lib/stores/connectivity.svelte';
  import { ui } from '$lib/stores/ui.svelte';

  let { children } = $props();

  const queryClient = new QueryClient({
    defaultOptions: {
      queries: {
        staleTime: 30_000,
        gcTime: 30 * 60_000,
        retry: (attempt, error) => {
          if (attempt >= 2) return false;
          const api = normalizeError(error);
          const offline = api.isOffline || !onlineManager.isOnline();
          return offline || api.status >= 500;
        },
        refetchOnWindowFocus: false
      },
      mutations: { retry: 0 }
    }
  });

  $effect(() => {
    onlineManager.setOnline(connectivity.online);
  });

  onMount(() => {
    void initApp(queryClient);
  });
</script>

<QueryClientProvider client={queryClient}>
  {@render children()}
</QueryClientProvider>

<Toaster
  position="bottom-right"
  theme={ui.resolvedTheme}
  richColors
  closeButton
  toastOptions={{ style: 'font-family: Geist, system-ui, sans-serif;' }}
/>
