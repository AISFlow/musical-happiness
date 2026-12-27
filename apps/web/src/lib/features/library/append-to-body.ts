/**
 * A quote put into the body of a page or a card that is not open here, by one more writer of
 * its room (`Backend.openDoc`): it goes to whoever has the body open as typing does, and
 * nothing they wrote is written over, sent or not. A body written whole against what was
 * read (`readAt`) would take away what they had typed and not sent yet.
 *
 * Yjs comes with this, so it is fetched when a quote is put somewhere and no sooner.
 */
import * as Y from 'yjs';

import { getLocale } from '$lib/i18n/paraglide/runtime.js';
import { ROOM_LIMITS } from '$lib/logic/doc-room-waits.ts';
import { HEADINGS_EN, HEADINGS_KO, sectionNamed } from '$lib/logic/rnr-sections.ts';
import type { Backend, BodyDoc, BodyDocState } from '$lib/state/backend.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import type { QuoteBlock } from './cited-quote.ts';
import { targetContainers, writesIn, type TargetKind } from './quote-targets.ts';

/** The name of the body in its document (`BODY_FIELD` of the editor, which this does without). */
const BODY_FIELD = 'default';
/** The most bytes a quote takes as a change (`bytesOf`): the room's limit, and a little less. */
const QUOTE_BYTES = ROOM_LIMITS.updateBytes - 1024;
/** The largest id a client of a document has, and a clock written in as many bytes as any up to 2^28. */
const LONGEST_CLIENT = 0xffff_ffff;
const LONG_CLOCK = 2 ** 21;
/** How long the room is waited for, in milliseconds: to be let in, and to have the quote. */
const ROOM_WAIT = 15_000;

/**
 * What came of it. `unsure`: the quote was written and the room did not say that it has it,
 * so it may be there or not.
 */
export type Appended = 'saved' | 'read-only' | 'too-large' | 'unreachable' | 'unsure';

function element(name: string, ...children: (Y.XmlElement | Y.XmlText)[]): Y.XmlElement {
  const made = new Y.XmlElement(name);
  made.insert(0, children);
  return made;
}

const words = (text: string): Y.XmlText => new Y.XmlText(text);

function blockOf({ quoted, text, citation }: QuoteBlock): Y.XmlElement {
  const paragraph = element('paragraph', words([text, citation].filter(Boolean).join(' ')));
  return quoted ? element('blockquote', paragraph) : paragraph;
}

type Block = ReturnType<Y.XmlFragment['toArray']>[number];

/**
 * What a part of a line says, as the studio reads the letter's sections (`inlineText` of
 * academic-rnr/body.ts): a line break a new line, a name or a reference something and not
 * nothing, so that a heading names a section here if it does there.
 */
function inlineText(part: Block): string {
  if (part instanceof Y.XmlText) {
    return (part.toDelta() as { insert: unknown }[])
      .map(({ insert }) => (typeof insert === 'string' ? insert : ''))
      .join('');
  }
  if (!(part instanceof Y.XmlElement)) return '';
  if (part.nodeName === 'hardBreak') return '\n';
  if (part.nodeName === 'mention' || part.nodeName === 'reference') return '@';
  return part.getAttribute('label') ?? part.getAttribute('latex') ?? '';
}

/** The text of a heading; empty for any other block. */
const headingText = (block: Block): string =>
  block instanceof Y.XmlElement && block.nodeName === 'heading'
    ? block.toArray().map(inlineText).join('')
    : '';

const isEmptyLine = (block: Block | undefined): boolean =>
  block instanceof Y.XmlElement &&
  block.nodeName === 'paragraph' &&
  block.toArray().every((child) => child instanceof Y.XmlText && child.length === 0);

function responseHeading(): Y.XmlElement {
  const heading = new Y.XmlElement<{ level: number }>('heading');
  heading.setAttribute('level', 2);
  heading.insert(0, [words((getLocale() === 'ko' ? HEADINGS_KO : HEADINGS_EN).response)]);
  // Yjs takes a number and keeps it one, as the editor reads it; its types know of strings alone.
  return heading as unknown as Y.XmlElement;
}

/**
 * Puts `quote` at the end of a page, or of the response of an R&R item (under a heading of
 * its own where the item has none), before the empty lines there: they are left to write on.
 */
function putQuote(body: Y.XmlFragment, quote: readonly QuoteBlock[], kind: TargetKind): void {
  const blocks = body.toArray();
  let [start, end] = [0, blocks.length];
  if (kind === 'response') {
    const sections = blocks.map((block) => sectionNamed(headingText(block)));
    start = sections.indexOf('response') + 1;
    if (start === 0) {
      body.insert(end, [responseHeading(), ...quote.map(blockOf)]);
      return;
    }
    const next = sections.findIndex((section, at) => at >= start && section !== undefined);
    if (next !== -1) end = next;
  }
  while (end > start && isEmptyLine(blocks[end - 1])) end -= 1;
  body.insert(end, quote.map(blockOf));
}

/**
 * The most bytes the room is sent for `quote`. Each block takes its own beside its text, so a
 * note of many short lines is a large change of little text; and each names the block it is
 * put before, by whoever wrote that and when. So it is measured where that takes the most:
 * under a heading of its own, between two blocks of another who has written much.
 */
function bytesOf(quote: readonly QuoteBlock[]): number {
  const doc = new Y.Doc();
  const body = doc.getXmlFragment(BODY_FIELD);
  doc.clientID = LONGEST_CLIENT - 1;
  doc.getText('clock').insert(0, ' '.repeat(LONG_CLOCK));
  body.insert(0, [element('paragraph'), element('paragraph')]);
  const before = Y.encodeStateVector(doc);
  doc.clientID = LONGEST_CLIENT;
  doc.transact(() => {
    body.insert(1, [responseHeading(), ...quote.map(blockOf)]);
  });
  const { length } = Y.encodeStateAsUpdate(doc, before);
  doc.destroy();
  return length;
}

/** The page or the card a quote is put in. */
interface Target {
  readonly kind: TargetKind;
  readonly containerId: string;
  readonly blockId: string;
}

function throughRoom(
  backend: Pick<Backend, 'openDoc'>,
  workspaceId: string,
  { kind, containerId, blockId }: Target,
  quote: readonly QuoteBlock[],
): Promise<Appended> {
  return new Promise((resolve) => {
    // Unset while the room is being opened: it may tell its state before `openDoc` returns.
    let room: BodyDoc | undefined = undefined as BodyDoc | undefined;
    let [written, ended] = [false, false];
    const end = (came: Appended): void => {
      if (ended) return;
      ended = true;
      clearTimeout(timer);
      room?.close();
      resolve(came);
    };
    const timer = setTimeout(() => {
      end(written ? 'unsure' : 'unreachable');
    }, ROOM_WAIT);
    const hear = (state: BodyDocState): void => {
      if (ended) return;
      if (state.status === 'out' && !state.retrying) {
        end(written ? 'unsure' : 'unreachable');
      } else if (state.status === 'joined' && written) {
        if (!state.pending) end('saved');
      } else if (state.status === 'joined' && state.mode === 'read') {
        end('read-only');
      } else if (state.writable && state.doc) {
        const { doc } = state;
        // First: the change is told here before `transact` returns.
        written = true;
        doc.transact(() => {
          putQuote(doc.getXmlFragment(BODY_FIELD), quote, kind);
        });
        void room?.settle();
      }
    };
    room = backend.openDoc?.(workspaceId, containerId, blockId, {
      state: hear,
      // Let go before the server said that it has the quote: it may have had it all the same,
      // but for one too large to be sent.
      discarded: (why) => {
        end(why === 'update_too_large' ? 'too-large' : 'unsure');
      },
    });
    if (!room) end('unreachable');
    else if (ended) room.close();
    else {
      // Written before there was a room to be told to send it.
      if (written) void room.settle();
      hear(room.state);
    }
  });
}

/**
 * Puts `quote` where `target` says, joining an open container first as the reader's first
 * write there does. Where a quote may go is asked again here, whatever was chosen from.
 */
export async function insertQuote(
  workspace: Workspace,
  target: Target,
  quote: readonly QuoteBlock[],
): Promise<Appended> {
  const container = targetContainers(workspace, target.kind).find(
    ({ id }) => id === target.containerId,
  );
  if (!container) return 'read-only';
  if (bytesOf(quote) > QUOTE_BYTES) return 'too-large';
  const writes = await writesIn(workspace, container.id);
  if (writes === 'no') return 'read-only';
  if (writes === 'join') await workspace.backend.joinContainer(container.id);
  return throughRoom(workspace.backend, container.workspaceId, target, quote);
}
