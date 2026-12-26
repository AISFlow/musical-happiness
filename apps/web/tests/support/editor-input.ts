/** What a reader does to an editor in a simulated page: a paste, keys, a choice of text. */
import type { Editor } from '@tiptap/core';
import { TextSelection } from '@tiptap/pm/state';

/** A paste of what the clipboard holds, as the page hands it over (it has no clipboard of its own). */
export function pasteInto(editor: Editor, held: Partial<Record<string, string>>): void {
  const event = new Event('paste', { bubbles: true, cancelable: true });
  const clipboardData = {
    getData: (type: string) => held[type] ?? '',
    types: Object.keys(held),
    files: [],
    items: [],
  };
  Object.defineProperty(event, 'clipboardData', { value: clipboardData });
  editor.view.dom.dispatchEvent(event);
}

/** Types text as a keyboard does: one character at a time, through the editor's input handling. */
export function typeInto(editor: Editor, value: string): void {
  for (const character of value) {
    const { from, to } = editor.state.selection;
    const insert = () => editor.state.tr.insertText(character, from, to);
    const handled = editor.view.someProp('handleTextInput', (handle) =>
      handle(editor.view, from, to, character, insert),
    );
    if (!handled) editor.view.dispatch(insert());
  }
}

/** Chooses from `from` to `to`, without the scrolling a simulated page cannot do. */
export function chooseIn(editor: Editor, from: number, to = from): void {
  const { doc, tr } = editor.state;
  editor.view.dispatch(tr.setSelection(TextSelection.create(doc, from, to)));
}
