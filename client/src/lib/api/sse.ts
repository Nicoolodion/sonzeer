// Backend events re-emitted by the Rust SSE client. The webview never opens an
// EventSource (it cannot set an Authorization header).

import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { isTauri } from './client';
import type { JobEvent } from './types';

export interface ApiEventPayload {
  profile_id: string;
  event: JobEvent;
}

export async function listenApiEvents(
  handler: (payload: ApiEventPayload) => void
): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  return listen<ApiEventPayload>('api:event', (event) => handler(event.payload));
}

export async function listenAppEvent<T>(
  name: string,
  handler: (payload: T) => void
): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  return listen<T>(name, (event) => handler(event.payload));
}
