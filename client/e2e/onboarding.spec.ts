import { expect, test } from '@playwright/test';

// A minimal Tauri IPC stub so the SPA can run in a browser for a smoke test.
const tauriStub = `
  window.__TAURI_INTERNALS__ = {
    invoke: async (command, args) => {
      switch (command) {
        case 'auth_status':
          return { authenticated: false, profile: null, user: null, error: null };
        case 'auth_connect':
          return {
            server_name: 'Test Sonzeer',
            version: '0.1.0',
            registration_enabled: false,
            spotify_enabled: false,
            password_ok: true
          };
        case 'auth_login':
          return {
            authenticated: true,
            profile: {
              id: 'profile-1',
              base_url: 'https://music.example.com',
              server_name: 'Test Sonzeer',
              server_version: '0.1.0',
              role: 'user',
              remember_instance_password: false
            },
            user: {
              id: 'user-1',
              username: 'ada',
              display_name: 'Ada',
              role: 'user',
              is_active: true
            },
            error: null
          };
        case 'prefs_get':
          return {
            theme: 'dark', motion: 'full', density: 'comfortable', quality: 'best',
            gapless: true, scrobble: true, cover_cache_bytes: 536870912,
            playlist_shuffle: {}, active_profile: 'profile-1', last_search: []
          };
        case 'player_snapshot':
          return {
            queue: [], order: [], current: null, playing: false, buffering: false,
            position_ms: 0, duration_ms: null, volume: 0.9, shuffle: false,
            repeat: 'off', quality: 'best'
          };
        case 'profile_list':
          return { items: [], active: null };
        case 'api_request':
          return { status: 200, body: { items: [], next_cursor: null } };
        default:
          if (String(command).startsWith('plugin:event')) return 1;
          return null;
      }
    },
    transformCallback: () => 1,
    unregisterCallback: () => {},
    convertFileSrc: (path) => 'http://asset.localhost/' + encodeURIComponent(path)
  };
`;

test.beforeEach(async ({ page }) => {
  await page.addInitScript(tauriStub);
});

test('onboarding connects a server and signs in', async ({ page }) => {
  await page.goto('/welcome');
  await expect(page.getByRole('heading', { name: 'Music, kept whole.' })).toBeVisible();

  await page.getByRole('button', { name: 'Add server' }).click();
  await expect(page).toHaveURL(/\/connect$/);

  await page.getByPlaceholder('https://music.example.com').fill('https://music.example.com');
  await page.getByRole('button', { name: 'Continue' }).click();
  await expect(page).toHaveURL(/\/login$/);

  await page.getByLabel('Username').fill('ada');
  await page.getByLabel('Password').fill('secret');
  await page.getByRole('button', { name: 'Sign in' }).click();

  await expect(page).toHaveURL(/\/$/);
  await expect(page.getByRole('link', { name: 'Playlists' })).toBeVisible();
});

test('connect screen renders the server form', async ({ page }) => {
  await page.goto('/connect');
  await expect(page.getByRole('heading', { name: 'Connect a server' })).toBeVisible();
  await expect(page.getByPlaceholder('https://music.example.com')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Continue' })).toBeEnabled();
});
