// Thin binding for the vendored `tauri-plugin-media-session`.
//
// Metadata and playback state are pushed from Rust (`mobile_media.rs`); the
// plugin only exposes media button actions to JavaScript, so that is all this
// module needs.

import { addPluginListener, type PluginListener } from '@tauri-apps/api/core';

export type MediaAction = 'play' | 'pause' | 'stop' | 'next' | 'previous' | 'seek';

export interface MediaActionEvent {
  action: MediaAction;
  /** Target position in seconds, only present for `seek`. */
  seekPosition?: number;
}

export function onMediaAction(handler: (event: MediaActionEvent) => void): Promise<PluginListener> {
  return addPluginListener<MediaActionEvent>('media-session', 'media_action', handler);
}
