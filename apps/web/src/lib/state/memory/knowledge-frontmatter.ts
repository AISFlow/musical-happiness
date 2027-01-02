/**
 * The front matter of a page, for the backend in memory (`knowledge.ts`): kept in the page's
 * fields, its names once each, and refused where the server refuses it.
 */
import { titleKey } from '../../logic/title-links.ts';
import {
  ALIASES_MAX,
  PROPERTIES_MAX,
  TAGS_MAX,
  type PageFrontmatter,
  type PageProperty,
} from '../knowledge-types.ts';

import { fail } from './refuse.ts';
import type { StoredBlock } from './world.ts';

/** The field of a page's fields that holds its front matter (the server's `frontmatter`). */
export const FIELD = 'frontmatter';

/** Each name once with its original index, whatever its case, trimmed, empty ones left out. */
function onceIndexed(
  names: readonly string[],
  clean: (name: string) => string = (name) => name,
): { index: number; value: string }[] {
  const seen = new Set<string>();
  const kept: { index: number; value: string }[] = [];
  for (let index = 0; index < names.length; index += 1) {
    const value = clean((names[index] ?? '').trim());
    const key = titleKey(value);
    if (value !== '' && !seen.has(key)) {
      seen.add(key);
      kept.push({ index, value });
    }
  }
  return kept;
}

/** Each name once, whatever its case, trimmed, empty ones left out. */
export const once = (names: readonly string[], clean?: (name: string) => string): string[] =>
  onceIndexed(names, clean).map(({ value }) => value);

const URL_SCHEMES = ['http://', 'https://', 'mailto:'];

function urlRefusal(value: unknown): 'too_long' | 'invalid_format' | undefined {
  if (typeof value !== 'string') return 'invalid_format';
  if (Array.from(value).length > 500) return 'too_long';
  // eslint-disable-next-line no-control-regex -- matches server `is_address` control-char check
  if (/[\s\u0000-\u001f\u007f-\u009f]/.test(value)) return 'invalid_format';
  const low = value.toLowerCase();
  return URL_SCHEMES.some((s) => low.startsWith(s) && low.length > s.length)
    ? undefined
    : 'invalid_format';
}

/** The front matter as the server keeps it, or a refusal at the member it does not take. */
export function cleaned(written: PageFrontmatter): PageFrontmatter {
  const aliases = onceIndexed(written.aliases);
  const tags = onceIndexed(written.tags, (tag) => tag.replace(/^#+/, ''));
  const keys = new Set<string>();
  const properties: { index: number; prop: PageProperty }[] = [];
  for (const [index, raw] of written.properties.entries()) {
    const key = titleKey(raw.key);
    if (key === '' || keys.has(key)) continue;
    keys.add(key);
    const value = typeof raw.value === 'string' ? raw.value.trim() : raw.value;
    properties.push({ index, prop: { ...raw, key: raw.key.trim(), value } });
  }
  if (aliases.length > ALIASES_MAX)
    fail(400, 'too many other names', { field: 'aliases', reason: 'too_long' });
  const badTag = tags.find(({ value }) => /[\s#,]/.test(value));
  if (badTag)
    fail(400, 'a tag has no space', {
      field: `${badTag.index}`,
      within: 'tags',
      reason: 'invalid_format',
    });
  if (tags.length > TAGS_MAX) fail(400, 'too many tags', { field: 'tags', reason: 'too_long' });
  if (properties.length > PROPERTIES_MAX)
    fail(400, 'too many properties', { field: 'properties', reason: 'too_long' });
  for (const { index, prop } of properties) {
    const reason = prop.type === 'url' ? urlRefusal(prop.value) : undefined;
    if (reason)
      fail(400, 'invalid url property', { field: 'value', within: `properties/${index}`, reason });
  }
  return {
    aliases: aliases.map(({ value }) => value),
    tags: tags.map(({ value }) => value),
    properties: properties.map(({ prop }) => prop),
  };
}

export function frontmatterOf(block: StoredBlock): PageFrontmatter {
  const kept = block.fields[FIELD] as Partial<PageFrontmatter> | undefined;
  return {
    aliases: kept?.aliases ?? [],
    tags: kept?.tags ?? [],
    properties: kept?.properties ?? [],
  };
}
