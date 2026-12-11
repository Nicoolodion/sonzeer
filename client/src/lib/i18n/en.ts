// Single source of UI strings, i18n-ready. `t('nav.home')`.
export const messages = {
  app: {
    name: 'Sonzeer',
    tagline: 'Your music, kept lossless.'
  },
  nav: {
    home: 'Home',
    search: 'Search',
    library: 'Library',
    favorites: 'Favorites',
    playlists: 'Playlists',
    settings: 'Settings',
    admin: 'Admin',
    queue: 'Queue',
    activity: 'Activity'
  },
  auth: {
    welcome: 'Welcome',
    addServer: 'Add server',
    serverUrl: 'Server address',
    instancePassword: 'Server password',
    remember: 'Remember this server password',
    login: 'Sign in',
    register: 'Create account',
    username: 'Username',
    password: 'Password',
    displayName: 'Display name',
    email: 'Email (optional)',
    registrationClosed: 'Registration is closed on this server.',
    connecting: 'Connecting…'
  },
  common: {
    play: 'Play',
    pause: 'Pause',
    next: 'Next',
    previous: 'Previous',
    shuffle: 'Shuffle',
    repeat: 'Repeat',
    loading: 'Loading…',
    retry: 'Try again',
    cancel: 'Cancel',
    save: 'Save',
    delete: 'Delete',
    close: 'Close',
    search: 'Search',
    empty: 'Nothing here yet',
    offline: 'Offline'
  },
  home: {
    continue: 'Continue listening',
    recent: 'Recently played',
    added: 'Recently added',
    playlists: 'Your playlists',
    favorites: 'Favorites',
    hero: 'What do you want to hear?'
  },
  search: {
    placeholder: 'Search songs, albums, artists',
    libraryTab: 'Library',
    allTab: 'All music',
    preview: 'Preview',
    save: 'Save',
    add: 'Add to playlist',
    resolving: 'Resolving…',
    noResults: 'No matches.'
  },
  player: {
    nowPlaying: 'Now playing',
    queueEmpty: 'The queue is empty',
    buffering: 'Buffering',
    sleepTimer: 'Sleep timer',
    sleepOff: 'Off',
    sleepEndOfTrack: 'End of track',
    sleepMinutes: '{n} minutes',
    queueSave: 'Save as playlist',
    queuePlaylistName: 'Playlist name',
    queueMoveUp: 'Move up',
    queueMoveDown: 'Move down'
  },
  lyrics: {
    title: 'Lyrics',
    open: 'Lyrics',
    close: 'Close lyrics',
    refresh: 'Refresh lyrics',
    finding: 'Finding lyrics…',
    missing: 'No lyrics found',
    instrumental: 'Instrumental track',
    error: 'Could not load lyrics',
    retry: 'Retry',
    synced: 'Synced',
    plain: 'Plain lyrics'
  },
  activity: {
    title: 'Activity',
    active: 'In progress',
    recent: 'Recent',
    empty: 'No activity yet'
  },
  settings: {
    profiles: 'Servers',
    appearance: 'Appearance',
    playback: 'Playback',
    cache: 'Cache',
    account: 'Account',
    spotify: 'Spotify',
    about: 'About',
    noDownloads: 'Sonzeer does not download music. Playback is streamed and buffered in memory.'
  }
} as const;

type Leaves<T, Prefix extends string = ''> = {
  [K in keyof T & string]: T[K] extends string ? `${Prefix}${K}` : Leaves<T[K], `${Prefix}${K}.`>;
}[keyof T & string];

export type MessageKey = Leaves<typeof messages>;

export function t(key: MessageKey): string {
  const parts = key.split('.');
  let node: unknown = messages;
  for (const part of parts) {
    if (!node || typeof node !== 'object') return key;
    node = (node as Record<string, unknown>)[part];
  }
  return typeof node === 'string' ? node : key;
}
