/**
 * The settings of a board's or a wiki's site (`/s/{slug}`), as its admins keep them,
 * and the rules of its address the server holds it to: 4 to 64 small ASCII letters,
 * digits and hyphens, not at its ends, and not one the server keeps for itself.
 */

export interface PublicSite {
  /**
   * The address: `/s/<slug>`; empty for a container never published, and for a site
   * whose address another site took while it was in the trash.
   */
  slug: string;
  enabled: boolean;
  /** Empty for the container's title. */
  siteTitle: string;
  siteDescription: string;
  allowSearch: boolean;
  allowTemplateClone: boolean;
  allowIndexing: boolean;
  /**
   * When the settings last changed; absent for a container never published. A site
   * kept with no address lost it while in the trash: another site took it meanwhile.
   */
  updatedAt?: number;
}

/**
 * A site as the server tells it: its settings and when they last changed, which
 * says a site kept with no address lost it while in the trash.
 */
export function publicSiteOf(site: PublicSite): PublicSite {
  const settings = publicSiteSettingsOf(site);
  return site.updatedAt === undefined ? settings : { ...settings, updatedAt: site.updatedAt };
}

/** A site's settings as a write sends them: without when they last changed, the server's to say. */
export function publicSiteSettingsOf(site: PublicSite): PublicSite {
  const { slug, enabled, siteTitle, siteDescription } = site;
  const { allowSearch, allowTemplateClone, allowIndexing } = site;
  return {
    slug,
    enabled,
    siteTitle,
    siteDescription,
    allowSearch,
    allowTemplateClone,
    allowIndexing,
  };
}

/** A container that was never published: off, searchable once it is, nothing else. */
export const NO_SITE: PublicSite = {
  slug: '',
  enabled: false,
  siteTitle: '',
  siteDescription: '',
  allowSearch: true,
  allowTemplateClone: false,
  allowIndexing: false,
};

export const SITE_TITLE_MAX = 120;

/**
 * A title or a description as a site keeps it: the server refuses control characters
 * in either, so a run of them (a line break typed in the description) and the spaces
 * around it is one space; the ends are trimmed, as the server trims them.
 */
export function siteText(text: string): string {
  return text.replace(/\s*\p{Cc}[\s\p{Cc}]*/gu, ' ').trim();
}
export const SITE_DESCRIPTION_MAX = 300;
export const SLUG_MAX = 64;

/** The addresses the server keeps for itself. */
const RESERVED = new Set([
  'admin',
  'api',
  'auth',
  'book',
  'dav',
  'login',
  'org',
  's',
  'shared',
  'static',
  'w',
  'well-known',
]);

export type SlugProblem = 'required' | 'format' | 'reserved';

/** What is wrong with `slug` as an address, if anything. */
export function slugProblem(slug: string): SlugProblem | undefined {
  if (slug === '') return 'required';
  if (!/^[a-z0-9][a-z0-9-]{2,62}[a-z0-9]$/.test(slug)) return 'format';
  return RESERVED.has(slug) ? 'reserved' : undefined;
}

/** An address made of `text` (a title): its ASCII letters and digits, in lower case. */
export function slugFrom(text: string): string {
  return text
    .normalize('NFKD')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, SLUG_MAX)
    .replace(/-+$/, '');
}
