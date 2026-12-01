import type { ConnectResponse } from '$lib/api/types';

/** Transient onboarding state; the instance password never persists here. */
class OnboardingStore {
  baseUrl = $state('');
  instancePassword = $state('');
  remember = $state(true);
  server = $state<ConnectResponse | null>(null);

  reset(): void {
    this.baseUrl = '';
    this.instancePassword = '';
    this.remember = true;
    this.server = null;
  }
}

export const onboarding = new OnboardingStore();
