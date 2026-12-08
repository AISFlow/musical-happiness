/**
 * What `![[` offers in a body that may show transclusions (transclusion.ts):
 * the cards, pages and units the reader may see whose title has the words
 * typed, as `[[` offers them, and, after a `#`, the headings of the first of
 * them whose words have those typed after it, each the part below it to show
 * (`![[Plan#Steps`). The body itself is never offered: it cannot show itself.
 * The headings are read as a transclusion of it would read them, for the
 * reader (`Transcluded`): what the reader may not see offers none.
 */
import { headingsOf } from '$lib/editor/transclusion-parts.ts';
import { splitQuery, transclusionValue } from '$lib/editor/transclusion-read.ts';
import { isTransclusionHeading } from '$lib/editor/schema-rules.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';
import { acquireTranscluded } from '$lib/state/transcluded.svelte.ts';
import { mentionedIn } from '$lib/state/user-names.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { offered } from './body-references.ts';

/** How many headings the list offers. */
const HEADINGS_OFFERED = 20;

/** What may be shown whole: a card, a page, a unit. */
const SHOWN_KINDS = new Set(['card', 'page', 'unit']);

/** What `![[` offers in the body of `ownerId` for `query`, what was typed after it. */
export async function transclusionChoices(
  workspace: Workspace,
  query: string,
  ownerId: string,
): Promise<{ value: string; label: string }[]> {
  const { title, heading } = splitQuery(query);
  const place = { workspace };
  const found = (await referenceTitles(workspace).search(title)).filter(
    (linked) => linked.id !== ownerId && SHOWN_KINDS.has(linked.kind),
  );
  if (heading === undefined) {
    return found.map((linked) => ({ value: linked.id, label: offered(place, linked) }));
  }
  const first = found[0];
  if (!first) return [];
  const lease = acquireTranscluded(workspace, first.id);
  try {
    await lease.ensure();
    if (lease.read.state.status !== 'shown') return [];
    const { body } = lease.read.state;
    const users = mentionedIn(body);
    if (users.length > 0) await workspace.learnUsers(users);
    const mentionLabel = (userId: string): string =>
      workspace.userName(userId) ?? m['centerPanel.unknown-user']();
    const wanted = heading.toLocaleLowerCase();
    const whole = offered(place, first);
    const headings = headingsOf(body, mentionLabel)
      .filter((each) => isTransclusionHeading(each.text))
      .filter((each) => each.text.toLocaleLowerCase().includes(wanted))
      .slice(0, HEADINGS_OFFERED)
      .map((each) => ({
        value: transclusionValue({ id: first.id, heading: each.text }),
        label: `${whole} › ${each.text}`,
      }));
    return [{ value: first.id, label: whole }, ...headings];
  } finally {
    lease.release();
  }
}
