import { exit, onBackButtonPress } from '@tauri-apps/api/app';

import { isAndroid } from './platform';

let installed = false;

/**
 * Route the Android hardware/gesture back button through the SPA history.
 *
 * Registering the listener takes over Tauri's default WebView navigation, so
 * the handler must decide whether to go back or leave the app. iOS and desktop
 * never call the handler and keep their native behavior.
 */
export async function initAndroidBackButton(): Promise<void> {
  if (installed || !isAndroid()) return;
  installed = true;
  try {
    await onBackButtonPress(({ canGoBack }) => {
      if (canGoBack || window.history.length > 1) {
        window.history.back();
        return;
      }
      void exit(0).catch((error) => console.warn('cannot exit app', error));
    });
  } catch (error) {
    installed = false;
    console.warn('android back button unavailable', error);
  }
}
