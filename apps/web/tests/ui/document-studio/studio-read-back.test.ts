/**
 * A Word document saved whose bytes cannot be read back here: what was typed
 * while it went up is kept as the draft of the version saved before the draft
 * it was written over goes, and put back over that version once it opens, at
 * once or on "Try again", and where no draft is kept too.
 */
import { beforeEach, describe, expect, it, vi } from 'vitest';

import { StudioDocument } from '$lib/features/document-studio/studio-document.svelte.ts';
import { draftsOf } from '$lib/features/document-studio/studio-drafts.ts';
import { openPackage } from '$lib/features/document-studio/studio-package.ts';

import { setup } from '../../state/support.ts';
import { wordDocument } from '../../support/studio-files.ts';

vi.mock(import('$lib/features/document-studio/studio-package.ts'), async (original) => {
  const real = await original();
  return { ...real, openPackage: vi.fn(real.openPackage) };
});

beforeEach(() => {
  localStorage.clear();
  vi.mocked(openPackage).mockClear();
});

const TYPED = 'Typed while it saved';

/**
 * A Word document open, its heading edited and saved, its last heading typed
 * while the save goes up, and the next `unread` packages not to be opened.
 */
async function savedWhileTyping(unread: number, keepsDrafts = true) {
  const made = setup();
  await made.workspace.load();
  const board = made.workspace.containers.find((container) => container.kind === 'board');
  if (!board) throw new Error('the seed has no board');
  const report = new File([wordDocument()], 'report.docx');
  const { fileId } = await made.backend.upload(board.id, report);
  const file = { containerId: board.id, fileId };
  const doc = new StudioDocument(made.workspace, file, keepsDrafts);
  await doc.open();
  const blocks = doc.document?.blocks ?? [];
  const heading = blocks.findIndex((block) => block.text === 'Studio report');
  const later = blocks.findIndex((block) => block.text === 'Second part');
  doc.setBlock(heading, 'Saved report');
  const upload = made.backend.upload.bind(made.backend);
  vi.spyOn(made.backend, 'upload').mockImplementationOnce(async (...args) => {
    doc.setBlock(later, TYPED);
    return upload(...args);
  });
  for (let count = 0; count < unread; count += 1) {
    vi.mocked(openPackage).mockRejectedValueOnce(new Error('not to be read here'));
  }
  await doc.save();
  const place = { userId: made.workspace.me?.id ?? '', ...file };
  const drafts = () => draftsOf(place).map((draft) => [draft.base, draft.body]);
  return { doc, heading, later, count: blocks.length, drafts };
}

describe('a save that cannot be read back here', () => {
  it('keeps what was typed while it went up, over the version saved opened again', async () => {
    const { doc, heading, later, count, drafts } = await savedWhileTyping(1);
    expect(doc.saving).toEqual({ name: 'saved', version: 2 });
    expect(doc.status).toEqual({ name: 'ready' });
    expect(doc.base).toBe(2);
    expect(doc.blockText(heading)).toBe('Saved report');
    expect(doc.blockText(later)).toBe(TYPED);
    expect(doc.dirty).toBe(true);
    expect(doc.offer).toBeUndefined();
    expect(drafts()).toEqual([[2, { kind: 'blocks', count, edits: [[later, TYPED]] }]]);
  });

  it('opened again neither, keeps it as the draft of the version saved, put back on Try again', async () => {
    const { doc, heading, later, count, drafts } = await savedWhileTyping(2);
    expect(doc.status).toEqual({ name: 'failed', reason: 'unreadable' });
    expect(drafts()).toEqual([[2, { kind: 'blocks', count, edits: [[later, TYPED]] }]]);
    await doc.open();
    expect(doc.status).toEqual({ name: 'ready' });
    expect(doc.blockText(heading)).toBe('Saved report');
    expect(doc.blockText(later)).toBe(TYPED);
    expect(doc.offer).toBeUndefined();
  });

  it('where no draft is kept, puts it back on Try again from what this page holds', async () => {
    const { doc, later, drafts } = await savedWhileTyping(2, false);
    expect(doc.status).toEqual({ name: 'failed', reason: 'unreadable' });
    expect(drafts()).toEqual([]);
    await doc.open();
    expect(doc.blockText(later)).toBe(TYPED);
    expect(doc.dirty).toBe(true);
  });
});
