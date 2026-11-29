import { m } from '$lib/i18n/paraglide/messages.js';

export function entryFailureText(): { alert: string; retry: string } {
  return { alert: m.app_load_failed(), retry: m.app_retry() };
}
