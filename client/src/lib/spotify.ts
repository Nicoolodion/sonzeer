import { openUrl } from '@tauri-apps/plugin-opener';
import { toast } from 'svelte-sonner';

import { spotify } from '$lib/api/client';
import type { SpotifyStatus } from '$lib/api/types';

export interface SpotifyLink {
  authorize_url: string;
  expires_in: number;
  /** False when no browser launcher worked; show the URL to copy instead. */
  opened: boolean;
}

/**
 * Create an OAuth URL and try hard to open it. The Tauri opener only uses
 * `xdg-open` on Linux; `open_external` tries `$BROWSER`, `gio`, common browsers
 * and finally reports failure so the UI can show a copyable link.
 */
export async function startSpotifyLink(): Promise<SpotifyLink> {
  const authorize = await spotify.authorize();
  try {
    await spotify.openExternal(authorize.authorize_url);
    return { ...authorize, opened: true };
  } catch {
    try {
      await openUrl(authorize.authorize_url);
      return { ...authorize, opened: true };
    } catch {
      await navigator.clipboard.writeText(authorize.authorize_url).catch(() => {});
      toast.error('No browser could be opened. The Spotify link was copied to your clipboard.');
      return { ...authorize, opened: false };
    }
  }
}

/** Poll `/spotify/status` until the callback has linked the account. */
export function watchSpotifyLink(
  expiresIn: number,
  onConnected: (status: SpotifyStatus) => void,
  onExpired?: () => void
): () => void {
  const started = Date.now();
  const timer = setInterval(async () => {
    if (Date.now() - started > expiresIn * 1000) {
      clearInterval(timer);
      onExpired?.();
      return;
    }
    const status = await spotify.status().catch(() => null);
    if (status?.linked) {
      clearInterval(timer);
      onConnected(status);
    }
  }, 3000);
  return () => clearInterval(timer);
}
