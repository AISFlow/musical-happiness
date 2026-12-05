/**
 * The name the backend in memory keeps of an uploaded file, as the server keeps it
 * (`CleanFilename`): the last segment, composed, cut to 255 bytes before its extension;
 * a name that hides or turns its text, or one of more than 4096 bytes, is refused.
 */
import { describe, expect, it } from 'vitest';

import { BackendError } from '$lib/state/backend.ts';

import { setup } from './support.ts';

async function aBoard() {
  const made = setup();
  const [workspace] = await made.backend.workspaces();
  const [board] = await made.backend.boards(workspace?.id ?? '');
  if (!board) throw new Error('no board');
  return { backend: made.backend, boardId: board.id };
}

describe('the backend in memory names an upload as the server does', () => {
  it('keeps the last segment, composed, and cuts a long one before its extension', async () => {
    const { backend, boardId } = await aBoard();
    const kept = async (sent: string) =>
      (await backend.upload(boardId, new File(['x'], sent))).name;
    expect(await kept('한글 보고서: 2026?.pdf'.normalize('NFD'))).toBe('한글 보고서: 2026?.pdf');
    expect(await kept('C:\\fakepath\\이력서_최종(1).hwp')).toBe('이력서_최종(1).hwp');
    expect(await kept('NUL.pdf')).toBe('NUL.pdf');
    expect(await kept(`${'각'.repeat(100)}.hwp`.normalize('NFD'))).toBe(`${'각'.repeat(83)}.hwp`);
  });

  it('refuses what the server refuses', async () => {
    const { backend, boardId } = await aBoard();
    for (const sent of [
      'invoice\u202Efdp.exe',
      'a\u0000.txt',
      'a\u200B',
      'dir/',
      '..',
      'a'.repeat(4097),
    ]) {
      const refused = await backend.upload(boardId, new File(['x'], sent)).then(
        () => undefined,
        (error: unknown) => error,
      );
      expect(refused, sent).toBeInstanceOf(BackendError);
      expect((refused as BackendError).status, sent).toBe(400);
    }
  });
});
