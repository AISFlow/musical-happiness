/**
 * Which rule of front matter the reader's properties, other names or tags broke, by the
 * refusal's JSON Pointer into what was sent (the server's `PageFrontmatter::check`):
 * `/properties/<i>/key`, `/properties/<i>/value`, `/aliases/<i>`, `/tags/<i>`, and the
 * whole list for one too many. A name refused is told apart here as the server does it:
 * one front matter keeps for itself, one another property has, or one of the wrong form.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { PageFrontmatter } from '$lib/state/knowledge-types.ts';
import { isBackendError } from '$lib/state/problems.ts';

/** The names front matter keeps for itself, compared in lower case (`RESERVED_KEYS`). */
const RESERVED = new Set(['aliases', 'tags', 'title', 'created', 'updated', 'icon']);

/** How a property's name is compared (`name_key`): its letters in lower case. */
const nameKey = (name: string): string => name.toLowerCase();

function nameRefused(sent: PageFrontmatter, index: number): string {
  const name = sent.properties[index]?.key ?? '';
  if (RESERVED.has(nameKey(name))) return m.knowledge_refused_name_reserved({ name });
  const before = sent.properties.slice(0, index);
  if (before.some((one) => nameKey(one.key) === nameKey(name))) {
    return m.knowledge_refused_name_repeated({ name });
  }
  return m.knowledge_refused_name_form();
}

/** The line for a front matter the server refused (400), or `undefined` for any other failure. */
export function frontMatterRefusal(error: unknown, sent: PageFrontmatter): string | undefined {
  if (!isBackendError(error) || error.status !== 400) return undefined;
  for (const { pointer } of error.errors) {
    if (pointer === '/properties' || pointer === '/aliases' || pointer === '/tags') {
      return m.knowledge_refused_too_many();
    }
    const property = /^\/properties\/(\d+)\/(key|value)$/.exec(pointer ?? '');
    if (property) {
      const index = Number(property[1]);
      if (property[2] === 'key') return nameRefused(sent, index);
      return m.knowledge_refused_value({ name: sent.properties[index]?.key ?? '' });
    }
    if (pointer?.startsWith('/aliases/')) return m.knowledge_refused_alias();
    if (pointer?.startsWith('/tags/')) return m.knowledge_refused_tag();
  }
  return undefined;
}
