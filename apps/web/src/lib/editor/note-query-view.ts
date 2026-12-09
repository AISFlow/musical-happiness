/**
 * A question of the notes in the editor (note-query.ts): what it finds drawn
 * above its text, which is edited as the text of a code block is, while the
 * body can be written; what is drawn is none of the document, and its fields
 * write the text anew. Where nothing can ask, it is the code block alone.
 */
import type { Node as ProseMirrorNode } from '@tiptap/pm/model';
import type { EditorView, NodeView, ViewMutationRecord } from '@tiptap/pm/view';

import {
  NOTE_QUERY_LANGUAGE,
  isNoteQueryNode,
  type MountedNoteQuery,
  type NoteQueryHost,
} from './note-query.ts';

export class NoteQueryView implements NodeView {
  readonly dom: HTMLElement;
  readonly contentDOM: HTMLElement;
  readonly #view: EditorView;
  readonly #getPos: () => number | undefined;
  readonly #drawn: HTMLElement;
  readonly #source: HTMLElement;
  readonly #mounted: MountedNoteQuery | undefined;
  /** Follows the editor from read to write and back, which redraws no node. */
  readonly #editability: MutationObserver | undefined;
  #ready = false;
  #node: ProseMirrorNode;

  constructor(
    node: ProseMirrorNode,
    view: EditorView,
    getPos: () => number | undefined,
    host: NoteQueryHost | undefined,
  ) {
    this.#node = node;
    this.#view = view;
    this.#getPos = getPos;
    const page = view.dom.ownerDocument;
    this.dom = page.createElement('div');
    this.dom.dataset.noteQueryBlock = '';
    this.#drawn = page.createElement('div');
    this.#drawn.contentEditable = 'false';
    this.#source = page.createElement('pre');
    this.contentDOM = page.createElement('code');
    this.contentDOM.className = `language-${NOTE_QUERY_LANGUAGE}`;
    this.#source.append(this.contentDOM);
    this.dom.append(this.#drawn, this.#source);
    this.#source.hidden = false;
    this.#mounted = host?.mount(
      this.#drawn,
      node.textContent,
      view.editable,
      (text) => {
        this.#rewrite(text);
      },
      () => {
        this.#ready = true;
        this.#source.hidden = !this.#view.editable;
      },
    );
    if (this.#mounted) {
      this.#editability = new MutationObserver(() => {
        this.#source.hidden = this.#ready && !this.#view.editable;
        this.#mounted?.update(this.#node.textContent, this.#view.editable);
      });
      this.#editability.observe(view.dom, { attributeFilter: ['contenteditable'] });
    }
  }

  /** Writes the block's text anew, as typing it would. */
  #rewrite(text: string): void {
    const at = this.#getPos();
    if (at === undefined || !this.#view.editable) return;
    const { state } = this.#view;
    const from = at + 1;
    const to = from + this.#node.content.size;
    const tr =
      text === ''
        ? state.tr.delete(from, to)
        : state.tr.replaceWith(from, to, state.schema.text(text));
    this.#view.dispatch(tr);
  }

  update(node: ProseMirrorNode): boolean {
    if (!isNoteQueryNode(node)) return false;
    this.#node = node;
    this.#mounted?.update(node.textContent, this.#view.editable);
    return true;
  }

  /** What happens in what is drawn is its own: the fields take their keys and presses. */
  stopEvent(event: Event): boolean {
    return event.target instanceof Node && this.#drawn.contains(event.target);
  }

  ignoreMutation(mutation: ViewMutationRecord): boolean {
    if (mutation.type === 'selection') return false;
    return this.#drawn.contains(mutation.target);
  }

  destroy(): void {
    this.#editability?.disconnect();
    this.#mounted?.destroy();
  }
}
