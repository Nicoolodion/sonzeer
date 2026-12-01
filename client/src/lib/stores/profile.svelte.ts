import type { AuthUser, Profile, SessionView } from '$lib/api/types';

/** Authenticated identity and saved servers. */
class ProfileStore {
  status = $state<'loading' | 'authenticated' | 'anonymous'>('loading');
  profile = $state<Profile | null>(null);
  user = $state<AuthUser | null>(null);
  error = $state<string | null>(null);
  items = $state<Profile[]>([]);
  activeId = $state<string | null>(null);

  get authenticated(): boolean {
    return this.status === 'authenticated' && this.user !== null;
  }

  get isAdmin(): boolean {
    return this.user?.role === 'admin';
  }

  get displayName(): string {
    return this.user?.display_name || this.user?.username || this.profile?.server_name || '';
  }

  apply(view: SessionView): void {
    this.profile = view.profile;
    this.user = view.user;
    this.error = view.error?.detail ?? null;
    if (view.authenticated) {
      this.status = 'authenticated';
    } else if (view.profile) {
      this.status = 'anonymous';
    } else {
      this.status = 'anonymous';
    }
  }

  setServers(items: Profile[], active: string | null): void {
    this.items = items;
    this.activeId = active;
  }

  reset(): void {
    this.status = 'anonymous';
    this.profile = null;
    this.user = null;
    this.error = null;
    this.activeId = null;
  }
}

export const profile = new ProfileStore();
