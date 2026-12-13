/**
 * Which rule of front matter the reader's properties, other names or tags broke, by the
 * refusal's JSON Pointer into what was sent (the server's `PageFrontmatter::check`) and
 * its reason: `/properties/<i>/key`, `/properties/<i>/value`, `/aliases/<i>`,
 * `/tags/<i>`, and the whole list for one too many. A name refused is told apart by the
 * reason the server gives it: one front matter keeps for itself (`reserved`), one another
 * property has (`duplicate`), or one of the wrong form.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { PageFrontmatter } from '$lib/state/knowledge-types.ts';
import { isBackendError } from '$lib/state/problems.ts';

function nameRefused(name: string, reason: string): string {
  if (reason === 'reserved') return m.knowledge_refused_name_reserved({ name });
  if (reason === 'duplicate') return m.knowledge_refused_name_repeated({ name });
  return m.knowledge_refused_name_form();
}

/** The line for a front matter the server refused (400), or `undefined` for any other failure. */
export function frontMatterRefusal(error: unknown, sent: PageFrontmatter): string | undefined {
  if (!isBackendError(error) || error.status !== 400) return undefined;
  for (const { pointer, reason } of error.errors) {
    if (
      reason === 'too_long' &&
      (pointer === '/properties' || pointer === '/aliases' || pointer === '/tags')
    ) {
      return m.knowledge_refused_too_many();
    }
    const property = /^\/properties\/(\d+)\/(key|value)$/.exec(pointer ?? '');
    if (property) {
      const name = sent.properties[Number(property[1])]?.key ?? '';
      if (property[2] === 'key') return nameRefused(name, reason);
      return m.knowledge_refused_value({ name });
    }
    if (pointer === '/aliases' || pointer?.startsWith('/aliases/')) {
      return m.knowledge_refused_alias();
    }
    if (pointer === '/tags' || pointer?.startsWith('/tags/')) return m.knowledge_refused_tag();
  }
  return undefined;
}
