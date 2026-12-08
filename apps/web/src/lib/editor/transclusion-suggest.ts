/**
 * How a transclusion is put in (transclusion.ts): `![[` and the words of a
 * title offer the cards, pages and units the reader may see, and `#` after
 * them the headings of the first of those, each a part below a heading to
 * show (`![[Plan#Steps`). What is chosen takes the place of what was typed:
 * of the line, where it was all the line held, or after it. The slash menu's
 * entry types the `![[` (`transclusionEntry`).
 *
 * The list is offered only where a transclusion may stand, a line of the
 * document or of what a toggle hides, and not in code; `[[` without the `!`
 * is a reference's (reference.ts). An entry's value is the identifier, and
 * the heading after a `#` (`transclusionValue`).
 */
import type { Editor } from '@tiptap/core';
import { PluginKey } from '@tiptap/pm/state';
import { Suggestion, type SuggestionMatch, type Trigger } from '@tiptap/suggestion';

import { m } from '$lib/i18n/paraglide/messages.js';

import { boardViewPlace, HOLDERS } from './board-view-place.ts';
import type { SuggestionEntry, SuggestionRenderer } from './extensions.ts';
import { isBlockId } from './schema-rules.ts';
import type { SlashEntry } from './slash-menu.ts';
import { targetOf, type TranscludedTarget } from './transclusion-read.ts';

/** What opens the list. */
export const TRANSCLUSION_TRIGGER = '![[';

/** The longest title and heading looked for after `![[`. */
const LONGEST_QUERY = 120;

/** The length of an identifier, which an entry's value begins with. */
const ID_LENGTH = 36;

/**
 * What is being typed after `![[` at the cursor, if anything is: up to the
 * cursor within the line, a `]` or a node that is not text ending it; only
 * in a line where a transclusion may stand, and not in code.
 */
export function transclusionMatch({ $position }: Trigger): SuggestionMatch {
  if ($position.parent.type.spec.code) return null;
  if ($position.marks().some((mark) => mark.type.spec.code)) return null;
  if ($position.depth < 1 || !HOLDERS.has($position.node($position.depth - 1).type.name)) {
    return null;
  }
  const before = $position.parent.textBetween(0, $position.parentOffset, undefined, '￼');
  const index = before.lastIndexOf(TRANSCLUSION_TRIGGER);
  if (index === -1) return null;
  const query = before.slice(index + TRANSCLUSION_TRIGGER.length);
  if (query.length > LONGEST_QUERY || /[\]￼\n]/.test(query)) return null;
  return {
    range: { from: $position.start() + index, to: $position.pos },
    query,
    text: `${TRANSCLUSION_TRIGGER}${query}`,
  };
}

/** The words of a title and of a heading in what was typed: `Plan#Steps` is both, `Plan` a title. */
export function splitQuery(query: string): { title: string; heading: string | undefined } {
  const at = query.indexOf('#');
  return at === -1
    ? { title: query.trim(), heading: undefined }
    : { title: query.slice(0, at).trim(), heading: query.slice(at + 1).trim() };
}

/** The value of an entry that shows `target`. */
export function transclusionValue(target: TranscludedTarget): string {
  return target.heading === undefined ? target.id : `${target.id}#${target.heading}`;
}

/** What an entry's value shows; nothing for one that names nothing. */
export function targetOfValue(value: string): TranscludedTarget | undefined {
  const id = value.slice(0, ID_LENGTH);
  if (!isBlockId(id)) return undefined;
  const rest = value.slice(ID_LENGTH);
  if (rest === '') return { id };
  return rest.startsWith('#') ? targetOf(id, rest.slice(1)) : undefined;
}

/** The list `![[` offers, put in by `choices`. */
export function transclusionSuggestion(
  editor: Editor,
  choices: (query: string) => SuggestionEntry[] | Promise<SuggestionEntry[]>,
  render: SuggestionRenderer | undefined,
) {
  return Suggestion<SuggestionEntry, SuggestionEntry>({
    editor,
    pluginKey: new PluginKey('transclusionSuggestion'),
    char: TRANSCLUSION_TRIGGER,
    findSuggestionMatch: transclusionMatch,
    items: ({ query }) => choices(query),
    command: ({ editor: current, range, props }) => {
      const target = targetOfValue(props.value);
      if (!target) return;
      current.chain().focus().deleteRange(range).setTransclusion(target).run();
    },
    ...(render ? { render } : {}),
  });
}

/** The entry of the slash menu that types `![[` where a transclusion may stand; none elsewhere. */
export function transclusionEntry(editor: Editor): SlashEntry[] {
  return boardViewPlace(editor.state.selection)
    ? [
        {
          value: 'transclusion',
          label: m.editor_slash_transclusion(),
          words: ['embed', 'transclusion', 'note', 'page', '임베드', '문서', '노트', '페이지'],
          run: (chosen) => chosen.chain().focus().insertContent(TRANSCLUSION_TRIGGER).run(),
        },
      ]
    : [];
}
