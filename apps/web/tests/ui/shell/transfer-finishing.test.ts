/**
 * An import's card (TransferCard.svelte) before and after the server holds it:
 * Stop while its bytes go up; once the import is asked for, no Stop, the words
 * that the server is finishing it, and the focus kept on the card; then how it
 * ended, as the server answered, or that it may still be going on when its answer
 * was lost. The focus does not fall to the page when the card changes or goes.
 */
import { cleanup, render, screen, within } from '@testing-library/svelte';
import { flushSync, tick } from 'svelte';
import { afterEach, describe, expect, it } from 'vitest';

import Transfers from '$lib/features/shell/Transfers.svelte';
import { BackendError } from '$lib/state/backend.ts';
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
  let fail: (error: unknown) => void = () => undefined;
  const done = transfers.run('import', 'key', 'boards.fvoci', (given) => {
    options = given;
    return new Promise<string>((resolve, reject) => {
      finish = resolve;
      fail = reject;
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
  const refuse = (error: unknown): void => {
    fail(error);
  };
  return { transfers, done, held, card, finish: answer, refuse };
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

  it('does not ask again when the server gives it back to wait for room', () => {
    const { card, held } = importing();
    flushSync(() => {
      within(card()).getByRole('button', { name: 'Stop boards.fvoci' }).click();
    });
    held(true);
    const elsewhere = document.createElement('input');
    document.body.append(elsewhere);
    elsewhere.focus();
    held(false);
    expect(within(card()).queryByRole('button', { name: 'Keep going' })).toBeNull();
    expect(within(card()).getByRole('button', { name: 'Stop boards.fvoci' })).toBeTruthy();
    expect(document.activeElement).toBe(elsewhere);
  });

  it('is reached by F8 at its line when nothing in the stack is a button', () => {
    const { card, held } = importing();
    held(true);
    flushSync(() => {
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'F8' }));
    });
    expect(card().contains(document.activeElement)).toBe(true);
    expect(document.activeElement?.textContent).toContain('The server is finishing');
  });

  it('keeps its line out of the focus order until the server holds it', () => {
    const { card } = importing();
    const line = within(card()).getByText('Importing boards.fvoci');
    expect(line.hasAttribute('tabindex')).toBe(false);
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

  it('says the server may still be importing it when its answer was lost, until dismissed', async () => {
    const { card, held, refuse, done } = importing();
    held(true);
    refuse(new BackendError(0, { detail: 'no answer' }));
    await done;
    await tick();
    expect(card()).toHaveAttribute('data-unanswered');
    expect(card()).not.toHaveAttribute('data-finishing');
    expect(card().textContent).toContain('The server may still be importing boards.fvoci.');
    expect(card().textContent).toContain('Look at what came in before you import it again.');
    expect(card().querySelector('progress')).toBeNull();
    within(card()).getByRole('button', { name: 'Dismiss boards.fvoci' }).click();
    await tick();
    expect(screen.queryByTestId('transfers')).toBeNull();
  });
});

describe('the focus on a card the server held', () => {
  /** The focus brought to the stack by F8 from a field, which it goes back to. */
  function reached(): HTMLInputElement {
    const field = document.createElement('input');
    document.body.append(field);
    field.focus();
    flushSync(() => {
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'F8' }));
    });
    return field;
  }

  it('goes back where it came from when the card goes with a failure', async () => {
    const { held, refuse, done, card } = importing();
    held(true);
    const field = reached();
    expect(card().contains(document.activeElement)).toBe(true);
    refuse(new BackendError(422, { type: '/problems/unreadable', detail: 'not an archive' }));
    await done;
    flushSync();
    expect(screen.queryByTestId('transfers')).toBeNull();
    expect(document.activeElement).toBe(field);
  });

  it('moves to the card’s button when the server ends it', async () => {
    const { held, finish, done, card } = importing();
    held(true);
    reached();
    finish('summary');
    await done;
    flushSync();
    expect(document.activeElement).toBe(
      within(card()).getByRole('button', { name: 'Dismiss boards.fvoci' }),
    );
  });

  it('moves to Stop when the server gives it back to wait for room', () => {
    const { held, card } = importing();
    held(true);
    reached();
    held(false);
    expect(document.activeElement).toBe(
      within(card()).getByRole('button', { name: 'Stop boards.fvoci' }),
    );
  });
});
