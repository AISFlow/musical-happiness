/**
 * What the account settings show of where the account's personal data came
 * from (`CollectionSources.svelte`), and the addresses that open them at one of
 * their parts: the privacy part, which the yearly privacy notice links to, and the
 * security part (the passkeys).
 */
import type { CollectionSource } from '$lib/state/backend.ts';

/**
 * A part of the account settings an address opens them at (`/?settings=<part>`):
 * `privacy` is where the yearly privacy notice links to
 * (`crates/server/src/app/privacy_notice.rs`), `security` the passkeys.
 */
export type SettingsPart = 'privacy' | 'security';

const ASKED = 'settings';

/** The part of the account settings the page's address asks for, if any. */
export function settingsPartAsked(search: string): SettingsPart | undefined {
  const asked = new URLSearchParams(search).get(ASKED);
  return asked === 'privacy' || asked === 'security' ? asked : undefined;
}

/** The address without what asked for a part of the settings: told once, not on a reload. */
export function withoutSettingsPartAsked(url: string): string | undefined {
  const parsed = new URL(url);
  if (settingsPartAsked(parsed.search) === undefined) return undefined;
  parsed.searchParams.delete(ASKED);
  return `${parsed.pathname}${parsed.search}${parsed.hash}`;
}

/** The host of a provider's issuer, which names the provider; none for one that is no URL. */
export function providerHost(issuer: string | null): string | undefined {
  if (!issuer) return undefined;
  try {
    return new URL(issuer).host || undefined;
  } catch {
    return undefined;
  }
}

/** A key for a source among the account's: no two are of one kind, place and time. */
export function sourceKey(source: CollectionSource): string {
  const place =
    source.kind === 'oidc'
      ? `${source.issuer ?? ''}|${source.organization ?? ''}`
      : source.kind === 'invitation'
        ? (source.organization ?? '')
        : '';
  return `${source.kind}|${place}|${source.firstAt}`;
}
