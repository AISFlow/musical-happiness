/**
 * What the reader asked for on the page of their work and is answered after they have gone:
 * to another workspace, off the page, out of their account, or from a space that locked.
 */
import { fireEvent, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';

import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { settle } from '../../state/support.ts';

import {
  exportLine,
  held,
  list,
  look,
  open,
  opened,
  openPage,
  press,
  refused,
  savedFiles,
  titles,
  world,
} from './support.ts';

const locks = (workspace: Workspace) => {
  if (workspace.info) workspace.info = { ...workspace.info, passwordRequired: true };
};
const enters = (workspace: Workspace) => {
  if (workspace.info) workspace.info = { ...workspace.info, id: 'another' };
};
const signsIn = (workspace: Workspace) => {
  if (workspace.me) workspace.me = { ...workspace.me, id: 'somebody-else' };
};

describe('a batch', () => {
  /** Six cards of the reader's besides the late one, all pressed done and none answered. */
  async function pressed() {
    const made = await world();
    for (let at = 1; at <= 6; at += 1) await made.addCard(`Card ${at}`, '2026-12-21');
    const { unmount } = open(made);
    await list();
    await look('due');
    const { answer, asked } = held();
    const write = made.backend.patchCard.bind(made.backend);
    const patch = vi.spyOn(made.backend, 'patchCard').mockImplementation(async (...sent) => {
      await asked;
      return write(...sent);
    });
    await press('my-work-choose-shown');
    await press('my-work-batch-done');
    return { ...made, unmount, answer, patch };
  }

  it('sends nothing more once the page is left, and says that not all was saved', async () => {
    const { workspace, me, unmount, answer, patch } = await pressed();
    vi.spyOn(console, 'error').mockImplementation(() => undefined);
    unmount();
    answer();
    await settle();
    expect(patch.mock.calls.map(([, , , telling]) => telling)).toEqual(
      Array.from({ length: 4 }, () => ({ account: me })),
    );
    expect(workspace.problems).toMatchObject([{ action: 'save' }]);
  });

  it('sends nothing more, and says nothing, to somebody else who signed in', async () => {
    const { workspace, answer, patch } = await pressed();
    signsIn(workspace);
    answer();
    await settle();
    expect([patch.mock.calls.length, workspace.problems]).toEqual([4, []]);
    // Of the eight, the four that were not sent are as they were.
    expect(titles()).toHaveLength(4);
  });

  it('says that the session is over, whatever was refused before it', async () => {
    const { workspace, answer, patch } = await pressed();
    let count = 0;
    patch.mockImplementation(() => {
      count += 1;
      return Promise.reject(refused(count === 2 ? 401 : 400));
    });
    const report = vi.spyOn(workspace, 'report').mockImplementation(() => undefined);
    answer();
    await settle();
    expect(report.mock.calls).toMatchObject([['save', { status: 401 }]]);
  });
});

describe('a focus', () => {
  it.each([
    ['another workspace is entered', enters, 'another'],
    ['the space locks', locks, undefined],
    ['somebody else signs in', signsIn, undefined],
  ])('starts nothing when %s before its code is here', async (_, leave, workspaceId) => {
    const made = await world();
    const { rerender } = openPage(made);
    await list();
    void press('my-work-focus');
    leave(made.workspace);
    if (workspaceId) await rerender({ workspaceId });
    await import('$lib/features/today/focus-session.svelte.ts');
    await settle();
    expect(Object.keys(localStorage).filter((key) => key.startsWith('fvoci:focus:'))).toEqual([]);
  });
});

describe('a file', () => {
  it.each([
    ['another workspace is entered', enters],
    ['the space locks', locks],
    ['somebody else signs in', signsIn],
  ])('is not saved when %s before it is made, nor before the names are read', async (_, leave) => {
    const made = await opened();
    const files = savedFiles();
    const { info, me } = made.workspace;
    const { answer, asked } = held();
    const learn = vi.spyOn(made.workspace, 'learnUsers').mockReturnValue(asked);
    void fireEvent.click(await exportLine(/CSV/));
    await vi.waitFor(() => {
      expect(learn).toHaveBeenCalledOnce();
    });
    leave(made.workspace);
    answer();
    await settle();
    expect(files).toEqual([]);

    Object.assign(made.workspace, { info, me });
    await list();
    await settle();
    learn.mockClear();
    void fireEvent.click(await exportLine(/CSV/));
    leave(made.workspace);
    await import('$lib/features/my-work/my-work-save.ts');
    await settle();
    expect([files, learn.mock.calls]).toEqual([[], []]);
    expect(screen.queryAllByRole('alert')).toEqual([]);
  });
});
