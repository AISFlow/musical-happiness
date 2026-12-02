/**
 * A suggestion of the AI assistant put at the end of a body
 * (editor/append-markdown.ts): read as Markdown, after what the body has,
 * undone by the editor's undo, and refused by a body that only reads.
 */
import { Editor } from '@tiptap/core';
import { afterEach, describe, expect, it } from 'vitest';
import * as Y from 'yjs';

import { appendMarkdown } from '$lib/editor/append-markdown.ts';
import { BODY_FIELD } from '$lib/editor/body-editor.ts';
import { BodyTidy } from '$lib/editor/body-tidy.ts';
import { CheckedCollaboration } from '$lib/editor/content-check.ts';
import { bodyExtensions } from '$lib/editor/extensions.ts';
import { toStoredDoc, validateDoc, type DocNode } from '$lib/editor/schema.ts';
import { normalizeQuizMarkdown } from '$lib/features/ai/quiz-markdown.ts';

const editors: Editor[] = [];

function create(editable = true): Editor {
  const made = new Editor({
    element: document.createElement('div'),
    extensions: bodyExtensions(),
    content: {
      type: 'doc',
      content: [{ type: 'paragraph', content: [{ type: 'text', text: '회의' }] }],
    },
    editable,
  });
  editors.push(made);
  return made;
}

afterEach(() => {
  for (const made of editors.splice(0)) made.destroy();
});

const blocks = (editor: Editor): string[] =>
  (toStoredDoc(editor.getJSON() as DocNode).content ?? []).map((node) => node.type);

describe('a suggestion put at the end of a body', () => {
  it('comes after what the body has, as the blocks its Markdown stands for', () => {
    const editor = create();
    expect(appendMarkdown(editor, '## 할 일\n\n- [ ] 배포 준비\n- [x] 회의록')).toBe(true);
    expect(blocks(editor)).toEqual(['paragraph', 'heading', 'taskList']);
    expect(editor.getText()).toContain('배포 준비');
    expect(editor.commands.undo()).toBe(true);
    expect(blocks(editor)).toEqual(['paragraph']);
  });

  it('keeps a line that starts with a date as Korean writes it as text', () => {
    const editor = create();
    expect(appendMarkdown(editor, '2026. 11. 30. 배포 회의\n- [ ] 준비')).toBe(true);
    expect(blocks(editor)).toEqual(['paragraph', 'paragraph', 'taskList']);
    expect(editor.getText()).toContain('2026. 11. 30. 배포 회의');
  });

  it('is refused by a body that only reads, and by nothing to put', () => {
    expect(appendMarkdown(create(false), '- [ ] 배포')).toBe(false);
    const editor = create();
    expect(appendMarkdown(editor, '   ')).toBe(false);
    expect(blocks(editor)).toEqual(['paragraph']);
  });

  it('isolates the AI insertion from immediate prior and follow-up typing in undo history', () => {
    const editor = create();
    editor.view.dispatch(editor.state.tr.insertText(' 메모', editor.state.doc.content.size - 1));
    expect(editor.getText()).toBe('회의 메모');

    expect(appendMarkdown(editor, '- [ ] AI 체크리스트')).toBe(true);
    expect(editor.getText()).toContain('회의 메모');
    expect(editor.getText()).toContain('AI 체크리스트');

    editor.view.dispatch(editor.state.tr.insertText(' 후속', editor.state.doc.content.size - 1));
    expect(editor.getText()).toContain('후속');

    // First undo reverts only the follow-up typing.
    expect(editor.commands.undo()).toBe(true);
    expect(editor.getText()).not.toContain('후속');
    expect(editor.getText()).toContain('AI 체크리스트');

    // Second undo reverts only the AI insertion while preserving prior user typing.
    expect(editor.commands.undo()).toBe(true);
    expect(editor.getText()).not.toContain('AI 체크리스트');
    expect(editor.getText()).toBe('회의 메모');
  });

  it('appends normalized self-check quiz details blocks with single-step undo across collaborative Yjs peers', () => {
    const docA = new Y.Doc();
    const docB = new Y.Doc();
    const sync = (): void => {
      Y.applyUpdate(docB, Y.encodeStateAsUpdate(docA));
      Y.applyUpdate(docA, Y.encodeStateAsUpdate(docB));
    };

    const makeCollab = (doc: Y.Doc): Editor => {
      const made = new Editor({
        element: document.createElement('div'),
        extensions: [
          CheckedCollaboration.configure({ document: doc, field: BODY_FIELD }),
          BodyTidy.configure({}),
          ...bodyExtensions({ history: false }),
        ],
        editable: true,
      });
      editors.push(made);
      return made;
    };

    const editorA = makeCollab(docA);
    const editorB = makeCollab(docB);
    editorA.commands.setContent({
      type: 'doc',
      content: [{ type: 'paragraph', content: [{ type: 'text', text: '단원 본문' }] }],
    });
    sync();

    const quizMarkdown = normalizeQuizMarkdown(
      [
        '```markdown',
        '<details><summary>Q1. 소유권 규칙은?</summary>값마다 소유자가 하나입니다.</details>',
        '<details>',
        '<summary>Q2. 빌림 규칙은?</summary>',
        '불변 참조와 가변 참조는 동시에 쓸 수 없습니다.',
        '</details>',
        '<details>',
        '<summary>Q3. 코드 예시</summary>',
        '```rust',
        'let x = String::from("<details>");',
        '```',
        '</details>',
        '```',
      ].join('\n'),
    );

    expect(appendMarkdown(editorA, quizMarkdown)).toBe(true);
    sync();

    const storedA = toStoredDoc(editorA.getJSON() as DocNode);
    const storedB = toStoredDoc(editorB.getJSON() as DocNode);
    expect(validateDoc(storedA)).toEqual([]);
    expect(storedB).toEqual(storedA);
    expect(blocks(editorA)).toEqual(['paragraph', 'details', 'details', 'details']);

    const detailsNodes = (storedA.content ?? []).filter((node) => node.type === 'details');
    expect(detailsNodes).toHaveLength(3);
    expect(detailsNodes[0]?.content?.[0]?.type).toBe('detailsSummary');
    expect(detailsNodes[0]?.content?.[0]?.content?.[0]?.text).toBe('Q1. 소유권 규칙은?');
    expect(detailsNodes[0]?.content?.[1]?.type).toBe('detailsContent');
    expect(detailsNodes[0]?.content?.[1]?.content?.[0]?.type).toBe('paragraph');
    expect(detailsNodes[0]?.content?.[1]?.content?.[0]?.content?.[0]?.text).toBe(
      '값마다 소유자가 하나입니다.',
    );
    expect(detailsNodes[2]?.content?.[1]?.content?.[0]?.type).toBe('codeBlock');

    // A single Cmd+Z / undo removes all three quiz details blocks in one Yjs undo step.
    expect(editorA.commands.undo()).toBe(true);
    sync();
    expect(blocks(editorA)).toEqual(['paragraph']);
    expect(blocks(editorB)).toEqual(['paragraph']);
    expect(editorA.getText()).toBe('단원 본문');
    expect(editorB.getText()).toBe('단원 본문');
  });
});
