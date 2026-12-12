/**
 * An import's card (TransferCard.svelte) before and after the server holds it:
 * Stop while its bytes go up; once the import is asked for, no Stop, the words
 * that the server is finishing it, and the focus kept on the card; then how it
 * ended, as the server answered.
 */
import { cleanup, render, screen, within } from '@testing-library/svelte';
import { flushSync, tick } from 'svelte';
import { afterEach, describe, expect, it } from 'vitest';

import Transfers from '$lib/features/shell/Transfers.svelte';
import type { Workspace } from '$lib/state/workspace.svelte.ts';
import { Transfers as TransferList, type TransferOptions } from '$lib/state/transfers.svelte.ts';

afterEach(() => {
  cleanup();
  document.body.replaceChildren();
});

/** The stack with one import under way, its runner held by the test. */
function importing() {
  const shell = { report: () => undefined, ends: () => false, info: { id: 'one' } };
  const transfers = new TransferList(shell);
  const workspace = { transfers, info: { id: 'one' } } as unknown as Workspace;
  render(Transfers, { workspace });
  let options: TransferOptions | undefined;
  let finish: (value: string) => void = () => undefined;
  const done = transfers.run('import', 'key', 'boards.fvoci', (given) => {
    options = given;
    return new Promise<string>((resolve) => {
      finish = resolve;
    });
  });
  flushSync();
  const held = (yes: boolean): void => {
    flushSync(() => {
      options?.onHeld(yes);
    });
  };
  const card = (): HTMLElement =>
    screen.getByTestId('transfers').querySelector<HTMLElement>('[data-transfer="import"]') ??
    document.body;
  const answer = (value: string): void => {
    finish(value);
  };
  return { transfers, done, held, card, finish: answer };
}

describe('an import’s card', () => {
  it('offers Stop while the bytes go up', () => {
    const { card } = importing();
    expect(card()).not.toHaveAttribute('data-finishing');
    expect(within(card()).getByRole('button', { name: 'Stop boards.fvoci' })).toBeTruthy();
  });

  it('offers no Stop once the server holds it, and says the server is finishing it', () => {
    const { card, held } = importing();
    held(true);
    expect(card()).toHaveAttribute('data-finishing');
    expect(within(card()).queryByRole('button')).toBeNull();
    expect(card().textContent).toContain('The server is finishing boards.fvoci.');
    expect(card().textContent).toContain('It can no longer be stopped');
    const bar = card().querySelector('progress');
    expect(bar?.hasAttribute('value')).toBe(false);
    expect(screen.getByTestId('transfers-said').textContent).toContain(
      'The server is finishing boards.fvoci.',
    );
  });

  it('keeps the focus on the card when its Stop goes, and takes the question away', () => {
    const { card, held } = importing();
    const stop = within(card()).getByRole('button', { name: 'Stop boards.fvoci' });
    flushSync(() => {
      stop.focus();
    });
    held(true);
    expect(card().contains(document.activeElement)).toBe(true);

    held(false);
    flushSync(() => {
      within(card()).getByRole('button', { name: 'Stop boards.fvoci' }).click();
    });
    expect(within(card()).getByRole('button', { name: 'Keep going' })).toBe(document.activeElement);
    held(true);
    expect(within(card()).queryByRole('button')).toBeNull();
    expect(card().contains(document.activeElement)).toBe(true);
  });

  it('shows how it ended once the server answers', async () => {
    const { card, held, finish, done } = importing();
    held(true);
    finish('summary');
    expect(await done).toBe('summary');
    await tick();
    expect(card()).toHaveAttribute('data-finished');
    expect(card()).not.toHaveAttribute('data-finishing');
    expect(card().textContent).toContain('boards.fvoci is imported.');
    expect(within(card()).getByRole('button', { name: 'Dismiss boards.fvoci' })).toBeTruthy();
  });
});
