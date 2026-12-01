<script lang="ts">
  import '../app.css';
  import { QueryClient } from '@tanstack/query-core';
  import { QueryClientProvider } from '@tanstack/svelte-query';
  import { Toaster } from 'svelte-sonner';
  import { onMount } from 'svelte';

  import { normalizeError } from '$lib/api/errors';
  import { initApp } from '$lib/app';
  import { ui } from '$lib/stores/ui.svelte';

  let { children } = $props();

  const queryClient = new QueryClient({
    defaultOptions: {
      queries: {
        staleTime: 30_000,
        gcTime: 30 * 60_000,
        retry: (attempt, error) => {
          const api = normalizeError(error);
          if (api.isUnauthorized || api.isRateLimited) return false;
          return attempt < 2;
        },
        refetchOnWindowFocus: false
      },
      mutations: { retry: 0 }
    }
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
