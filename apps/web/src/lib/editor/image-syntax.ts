/**
 * An image written as Markdown writes one, `![what it shows](attachments/name.png)`,
 * in the body itself: the image, once the file it names is found.
 *
 * It is written with the last `)`, or pasted or dropped (alone, or in a text read as
 * Markdown, which leaves such an image as it is written: markdown-paste.ts).
 * Either way the body holds the text first. Whose file it is takes asking
 * (the files of the board or the wiki, `attachments`), so the text is held
 * where it is through what is written meanwhile, by others too
 * (shared-place.ts), and gives way to the image, if it still says the same,
 * in a step of the undo of its own: undone, it is the text again, and stays.
 *
 * A document names an uploaded file and never an address (files.ts), and the
 * page draws no other image. So only two addresses are of an image: a path
 * under `attachments/`, and the address this app gives a file of the body
 * shown. Any other (another site's, `data:`, `javascript:`), and one that
 * names no file there is, stays the text it is. A file no browser draws as a
 * picture becomes a file block, as it does when it is uploaded (uploads.ts).
 *
 * Not in code, nor in a line that is no paragraph, nor while suggesting, nor
 * where any of it was suggested (an image takes no suggestion mark, and would
 * take away whose words are still to be agreed to), nor in a text pasted as
 * plain text.
 */
import { Extension, InputRule } from '@tiptap/core';
import type { Node as DocumentNode, Slice } from '@tiptap/pm/model';
import {
  Plugin,
  PluginKey,
  TextSelection,
  type EditorState,
  type Transaction,
} from '@tiptap/pm/state';
import type { EditorView } from '@tiptap/pm/view';

import {
  resolveAttachmentsForBlocks,
  resolveAttachmentTarget,
  type AttachmentInput,
  type AttachmentLookup,
} from './attachments-markdown.ts';
import { dispatchIsolatedHistory } from './body-tidy.ts';
import { fileAt, mayNameFile } from './file-address.ts';
import { fileDetails } from './files.ts';
import { markdownToBlocks, type AttachmentResolution } from './markdown.ts';
import { isFileId, type DocNode } from './schema.ts';
import { fromShared, holdRange, onShared, rangeNow, type HeldRange } from './shared-place.ts';

export interface ImageSyntaxOptions {
  /** The files a path under `attachments/` may name; those the body shows are known without it. */
  loadAttachments: () => Promise<readonly AttachmentInput[]>;
  /** Whether an image may go in now. */
  allowed: () => boolean;
}

/**
 * An image as it is written: what it shows (brackets in it paired, one deep), its address
 * (in `<…>` where it holds spaces), a title. Each part is bounded and none takes what
 * starts another image, so that no text is slow to look through. Not one behind a
 * backslash, nor one that is the words of a link: a block opens no address.
 */
const WRITTEN =
  /(?<![\\[])!\[(?:\\.|[^[\]\\\n]|\[(?:\\.|[^[\]\\\n]){0,200}\]){0,2000}\]\((?:<[^<>\n]{1,2048}>|[^\s()<>]{1,2048}(?:\([^\s()<>]{0,2048}\)[^\s()<>]{0,2048}){0,8})(?:[ \t]{1,8}"[^"\n]{0,500}")?\)/;
const WRITTEN_LAST = new RegExp(`${WRITTEN.source}$`);
const WRITTEN_EACH = new RegExp(WRITTEN.source, 'g');

/** What a reader of pasted text gives for what it leaves to the readers after it. */
const LEFT = undefined as unknown as Slice;

/** What stands for a node in a line, as long as the node is there. */
const LEAF = '\uFFFC';

/** The marks of text that is suggested to go in or out (suggestion-marks.ts). */
const SUGGESTED: ReadonlySet<string> = new Set(['suggestionInsert', 'suggestionDelete']);

/** The kinds of picture that become images (uploads.ts), by the end of the file's name. */
const PICTURE = /\.(?:png|jpe?g|gif|webp|avif)$/i;

/** The block `written` is read as once its address is that of `file`: an image, or a file block. */
function blockOf(written: string, file: AttachmentResolution): DocNode | undefined {
  const { content } = markdownToBlocks(written, { resolveAttachment: () => file });
  const [block] = content;
  if (content.length !== 1) return undefined;
  return block?.type === 'image' || block?.type === 'file' ? block : undefined;
}

/** The address `written` gives, as Markdown reads it; nothing where it is read as no image. */
function addressOf(written: string): string | undefined {
  let address: string | undefined;
  markdownToBlocks(written, {
    resolveAttachment: (href, kind) => {
      if (kind === 'image') address = href;
      return undefined;
    },
  });
  return address;
}

/** The file `href` names, and whether it is a picture; nothing where none is known. */
async function fileOf(
  href: string,
  known: () => Promise<AttachmentLookup>,
): Promise<AttachmentResolution | undefined> {
  let fileId = fileAt(href);
  let name: string | undefined;
  if (fileId === undefined) {
    const files = await known();
    fileId = resolveAttachmentTarget(href, files);
    name = fileId && files.byId.get(fileId)?.originalName;
  } else {
    name = (await fileDetails(fileId))?.name;
  }
  if (!name || !fileId || !isFileId(fileId)) return undefined;
  // A list of files says nothing of their kind but the name: without an ending it is no picture.
  return { kind: PICTURE.test(name) ? 'image' : 'file', fileId };
}

interface Stretch {
  from: number;
  to: number;
}

/** An image written in the body, where it is now, while its file is being asked for. */
interface Written extends Stretch {
  key: number;
  text: string;
  href: string;
  /** Where it is in the shared document; none in an editor bound to none. */
  held: HeldRange | undefined;
  /** Moved by the writer's own change: held again once that is in the shared document. */
  stale: boolean;
}

type Change = { add: readonly Written[] } | { done: ReadonlySet<number> };

const heldKey = new PluginKey<readonly Written[]>('imageSyntax');
let holds = 0;

/** Where `each` is, as the shared document has it: its first letter tells, and how long it is. */
function sharedPlace(state: EditorState, each: Written): Stretch | null | undefined {
  const now = each.held && !each.stale ? rangeNow(state, each.held) : undefined;
  return now && { from: now.from, to: now.from + each.text.length };
}

/** Where `each` is after a transaction; nothing once its first letter is gone. */
function follow(each: Written, tr: Transaction, before: EditorState): Written | undefined {
  if (!tr.docChanged) return each;
  if (fromShared(tr)) {
    const now = sharedPlace(before, each);
    if (now === null) return undefined;
    if (now) return { ...each, ...now };
  }
  const [from, to] = [tr.mapping.map(each.from, 1), tr.mapping.map(each.to, -1)];
  return { ...each, from, to, stale: true };
}

/** Whether a text still says what it said, in a paragraph, not as code, and none of it suggested. */
function stands(doc: DocumentNode, { from, to, text }: Stretch & { text: string }): boolean {
  if (from >= to || to > doc.content.size) return false;
  const $from = doc.resolve(from);
  if ($from.parent.type.name !== 'paragraph' || to > $from.end()) return false;
  if (doc.textBetween(from, to, undefined, LEAF) !== text) return false;
  let taken = true;
  // With the spaces that go with it.
  const { start, end } = around(doc, from, to);
  doc.nodesBetween(start, end, (node) => {
    if (node.marks.some(({ type }) => type.spec.code || SUGGESTED.has(type.name))) taken = false;
  });
  return taken;
}

/** The images written between `from` and `to` whose address may be of a file here. */
function writtenIn(doc: DocumentNode, from: number, to: number): Written[] {
  const found: Written[] = [];
  doc.nodesBetween(from, to, (node, pos) => {
    if (!node.isTextblock) return true;
    if (node.type.name !== 'paragraph') return false;
    const line = node.textBetween(0, node.content.size, undefined, LEAF);
    if (!line.includes('](')) return false;
    for (const match of line.matchAll(WRITTEN_EACH)) {
      const [text] = match;
      const start = pos + 1 + match.index;
      const range = { from: start, to: start + text.length, text };
      if (range.to <= from || range.from >= to || !stands(doc, range)) continue;
      const href = addressOf(text);
      if (href === undefined || !mayNameFile(href)) continue;
      holds += 1;
      found.push({ key: holds, ...range, href, held: undefined, stale: true });
    }
    return false;
  });
  return found;
}

/**
 * What a transaction put in, each stretch where it is in its document. One by one: text
 * moved is taken out in one place and put in in another, and what is between is not new.
 */
function putIn(tr: Transaction): Stretch[] {
  return tr.mapping.maps.flatMap((map, index) => {
    const rest = tr.mapping.slice(index + 1);
    const stretches: Stretch[] = [];
    map.forEach((_from, _to, start, end) => {
      const [from, to] = [rest.map(start, 1), rest.map(end, -1)];
      if (from < to) stretches.push({ from, to });
    });
    return stretches;
  });
}

/** Where the line's words before `from` end, and those after `to` begin: the spaces and the line break between go. */
function around(doc: DocumentNode, from: number, to: number): { start: number; end: number } {
  const $from = doc.resolve(from);
  const line = $from.parent.textBetween(0, $from.parent.content.size, undefined, LEAF);
  const base = $from.start();
  let start = from;
  let end = to;
  while (start > base && /[ \t]/.test(line.charAt(start - base - 1))) start -= 1;
  while (/[ \t]/.test(line.charAt(end - base))) end += 1;
  if (doc.resolve(start).nodeBefore?.type.name === 'hardBreak') start -= 1;
  if (doc.resolve(end).nodeAfter?.type.name === 'hardBreak') end += 1;
  return { start, end };
}

/**
 * Puts `block` in the place of what is written from `from` to `to`: after the words before
 * it and before those after it, each a paragraph of its own. The line it stood on alone goes,
 * but not where a paragraph has to be (the first of a list's entry). A caret that was right
 * after it goes on in the line after the block. Nothing changes where no block may stand.
 */
function putInPlace(tr: Transaction, from: number, to: number, block: DocumentNode): void {
  const $from = tr.doc.resolve(from);
  const [holder, index] = [$from.node(-1), $from.index(-1)];
  const takes = (first: number, last: number): boolean =>
    holder.canReplaceWith(first, last, block.type);
  if (!takes(index + 1, index + 1)) return;
  const writing = tr.selection.empty && tr.selection.from === to;
  const { start, end } = around(tr.doc, from, to);
  tr.delete(start, end);
  const $at = tr.doc.resolve(start);
  const [offset, size] = [$at.parentOffset, $at.parent.content.size];
  let at = start + 1;
  // Whether what is after the block is the rest of the line.
  let rest = offset < size;
  if (size === 0 && takes(index, index + 1)) {
    at = $at.before();
    tr.replaceWith(at, $at.after(), block);
  } else if (rest && offset === 0 && takes(index, index)) {
    at = $at.before();
    tr.insert(at, block);
  } else {
    if (rest) tr.split(start);
    tr.insert(at, block);
  }
  if (!writing) return;
  const after = at + block.nodeSize;
  const next = tr.doc.resolve(after).nodeAfter;
  rest ||= next?.type.name === 'paragraph' && next.content.size === 0;
  const paragraph = tr.doc.type.schema.nodes.paragraph;
  if (!rest && paragraph) tr.insert(after, paragraph.create());
  tr.setSelection(TextSelection.create(tr.doc, after + 1)).scrollIntoView();
}

/** Puts the blocks found in the places of what was written, all in one step of the undo. */
function settle(view: EditorView, found: ReadonlyMap<number, DocNode>): void {
  dispatchIsolatedHistory(view, (state) => {
    const tr = state.tr;
    const held = (heldKey.getState(state) ?? []).filter(({ key }) => found.has(key));
    // From the last to the first: the places before one stay where they are.
    const places = held.map((each) => ({ ...each, ...(sharedPlace(state, each) ?? {}) }));
    for (const { key, from, to, text } of places.sort((a, b) => b.from - a.from)) {
      const block = found.get(key);
      if (block && stands(tr.doc, { from, to, text })) {
        putInPlace(tr, from, to, state.schema.nodeFromJSON(block));
      }
    }
    return tr;
  });
}

export const ImageSyntax = Extension.create<ImageSyntaxOptions>({
  name: 'imageSyntax',
  // Above the tables', whose reader of pasted text would keep this one from hearing of it.
  priority: 110,

  addOptions() {
    return { loadAttachments: () => Promise.resolve([]), allowed: () => true };
  },

  addInputRules() {
    const { editor, options } = this;
    return [
      new InputRule({
        find: WRITTEN_LAST,
        // The text goes in as it is typed; what it says is asked about right after.
        handler: ({ range, match }) => {
          const [text] = match;
          queueMicrotask(() => {
            const { view } = editor;
            if (editor.isDestroyed || !options.allowed()) return;
            const add = writtenIn(view.state.doc, range.from, range.from + text.length);
            if (add.length > 0) view.dispatch(view.state.tr.setMeta(heldKey, { add }));
          });
          return null;
        },
      }),
    ];
  },

  addProseMirrorPlugins() {
    const { options } = this;
    /** What is pasted now is pasted as plain text (Ctrl+Shift+V): it stays as it is written. */
    let plainly = false;
    const anew = (): boolean => {
      plainly = false;
      return false;
    };

    async function find(view: EditorView, written: readonly Written[]): Promise<void> {
      let files: Promise<AttachmentLookup> | undefined;
      const known = (): Promise<AttachmentLookup> =>
        (files ??= resolveAttachmentsForBlocks(
          options.loadAttachments,
          (view.state.doc.toJSON() as DocNode).content ?? [],
          fileDetails,
        ));
      const found = new Map<number, DocNode>();
      for (const { key, text, href } of written) {
        const file = await fileOf(href, known);
        const block = file && blockOf(text, file);
        if (block) found.set(key, block);
      }
      if (view.isDestroyed) return;
      if (found.size > 0 && view.editable && options.allowed()) settle(view, found);
      const done = new Set(written.map(({ key }) => key));
      view.dispatch(view.state.tr.setMeta(heldKey, { done } satisfies Change));
    }

    return [
      new Plugin<readonly Written[]>({
        key: heldKey,
        state: {
          init: () => [],
          apply(tr, held, before) {
            let next: readonly Written[] = held.flatMap((each) => follow(each, tr, before) ?? []);
            const change = tr.getMeta(heldKey) as Change | undefined;
            if (change && 'done' in change) next = next.filter(({ key }) => !change.done.has(key));
            if (change && 'add' in change) next = [...next, ...change.add];
            const from = tr.getMeta('uiEvent') as unknown;
            if ((from === 'paste' || from === 'drop') && !plainly && options.allowed()) {
              for (const { from: start, to } of putIn(tr)) {
                const known = new Set(next.map((each) => each.from));
                const written = writtenIn(tr.doc, start, to);
                next = [...next, ...written.filter((each) => !known.has(each.from))];
              }
            }
            return next;
          },
        },
        view: (view) => {
          const hold = (): void => {
            for (const each of heldKey.getState(view.state) ?? []) {
              if (!each.stale) continue;
              each.held = holdRange(view.state, each.from, each.to);
              each.stale = false;
            }
          };
          return {
            update: (_view, before) => {
              // Typed: its letters are in the shared document already.
              if (view.state.doc === before.doc) hold();
              const was = new Set((heldKey.getState(before) ?? []).map(({ key }) => key));
              const added = (heldKey.getState(view.state) ?? []).filter(({ key }) => !was.has(key));
              if (added.length > 0) void find(view, added);
            },
            destroy: onShared(view, hold),
          };
        },
        props: {
          handleDOMEvents: { paste: anew, drop: anew },
          clipboardTextParser: (_text, _$context, plain) => {
            plainly = plain;
            return LEFT;
          },
        },
      }),
    ];
  },
});
