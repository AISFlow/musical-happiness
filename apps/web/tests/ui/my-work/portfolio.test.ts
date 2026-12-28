/**
 * The page of the reader's work as a whole: the two weeks ahead, several cards changed together
 * and what stays chosen when some are refused, the reader's own day, and the list as a file.
 */
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { focusSession } from '$lib/features/today/focus-session.svelte.ts';
import { READ_ONLY_PERMISSIONS } from '$lib/state/backend.ts';

import MyWorkPage from '../../../src/app/MyWorkPage.svelte';
import { Router } from '../../../src/app/router.svelte.ts';
import { settle } from '../../state/support.ts';
import { stopClock, type TodayMade } from '../today/support.ts';

import {
  firstOf,
  held,
  list,
  look,
  open,
  opened,
  press,
  refused,
  titles,
  world,
} from './support.ts';

afterEach(() => {
  localStorage.clear();
});

const cell = (key: string) =>
  firstOf([...document.querySelectorAll<HTMLElement>(`[data-due="${key}"]`)]);
const chosen = () =>
  screen.getAllByTestId('my-work-choose').map((one) => one.getAttribute('aria-checked') === 'true');
const said = () => screen.getByTestId('my-work-said').textContent;
const choose = (title: string) =>
  fireEvent.click(screen.getByRole('checkbox', { name: `Select ${title}` }));

describe('the two weeks ahead', () => {
  it('counts the lens by day, and narrows the list to one until pressed again', async () => {
    await opened();
    await look('due');
    const cells = screen.getByTestId('my-work-horizon').querySelectorAll('button');
    expect([...cells].map((one) => Number(one.querySelector('.count')?.textContent))).toEqual([
      1,
      0,
      1,
      ...Array<number>(12).fill(0),
    ]);
    expect(cell('2026-12-28')).toHaveAccessibleName('Monday, December 28, cards due: 1');

    await fireEvent.click(cell('2026-12-28'));
    expect([titles(), cell('2026-12-28').getAttribute('aria-pressed')]).toEqual([
      ['Nobody'],
      'true',
    ]);
    // The lenses count what they show of that day, and the days what there is on each.
    expect(screen.getByTestId('my-work-lens-assigned')).toHaveTextContent('0');
    expect(cell('overdue')).toHaveTextContent('1');
    await fireEvent.click(cell('2026-12-28'));
    expect(titles()).toEqual(['Late', 'Nobody']);
    await fireEvent.click(cell('2026-12-27'));
    expect(titles()).toEqual([]);
    await press('my-work-clear');
    expect(titles()).toEqual(['Late', 'Nobody']);
  });

  it('is one stop of Tab, with the arrows from day to day', async () => {
    await opened();
    const stops = () =>
      [...screen.getByTestId('my-work-horizon').querySelectorAll('button')]
        .filter((one) => one.tabIndex === 0)
        .map((one) => one.dataset.due);
    expect(stops()).toEqual(['overdue']);
    cell('overdue').focus();
    for (const key of ['ArrowRight', 'ArrowRight', 'ArrowLeft']) {
      await fireEvent.keyDown(document.activeElement ?? document.body, { key });
    }
    expect(cell('2026-12-27')).toHaveFocus();
    expect(stops()).toEqual(['2026-12-27']);
  });
});

describe('several cards together', () => {
  it('moves them to a day, writing to none that is due on it already', async () => {
    const made = await opened();
    await look('due');
    const patch = vi.spyOn(made.backend, 'patchCard');
    await press('my-work-choose-shown');
    const bar = screen.getByRole('region', { name: 'Change the selected cards' });
    expect(bar).toHaveTextContent('2 selected');
    screen.getByTestId('my-work-batch-tomorrow').focus();
    await press('my-work-batch-tomorrow');
    await settle();
    expect(patch.mock.calls.map(([, id, sent]) => [id, sent.updatedProperties])).toEqual([
      [made.late.id, { due: { from: '2026-12-28' } }],
    ]);
    expect(said()).toBe('Updated: 2.');
    expect(screen.queryByTestId('my-work-batch')).toBeNull();
    expect(screen.getByRole('link', { name: 'Late' })).toHaveFocus();
  });

  it('writes a day that is picked at its button, and none while it is typed', async () => {
    const made = await opened();
    const patch = vi.spyOn(made.backend, 'patchCard');
    await choose('Late');
    expect(screen.queryByTestId('my-work-batch-set')).toBeNull();
    const date = screen.getByTestId('my-work-batch-date');
    await fireEvent.input(date, { target: { value: '2027-02-01' } });
    expect(patch).not.toHaveBeenCalled();
    await press('my-work-batch-set');
    await settle();
    expect(patch.mock.calls[0]?.[2]).toMatchObject({
      updatedProperties: { due: { from: '2027-02-01' } },
    });
  });

  it('keeps the refused chosen, says so once, and tries those alone again', async () => {
    const made = await world();
    for (let at = 1; at <= 6; at += 1) await made.addCard(`Card ${at}`, '2026-12-21');
    open(made);
    await list();
    const write = made.backend.patchCard.bind(made.backend);
    const { answer, asked } = held();
    const patch = vi.spyOn(made.backend, 'patchCard').mockImplementation(async (...sent) => {
      await asked;
      const { title } = await made.backend.card(sent[0], sent[1]);
      return /[25]$/.test(title) ? Promise.reject(refused(500)) : write(...sent);
    });
    const cards = vi.spyOn(made.backend, 'cards');
    await press('my-work-choose-shown');
    await press('my-work-batch-done');
    // All are done at once, four of them asked for; another press adds none, and lets none go.
    expect([titles(), patch.mock.calls.length]).toEqual([[], 4]);
    expect(screen.getByTestId('my-work-batch-count')).toHaveTextContent('Updating: 0 of 7');
    await press('my-work-batch-claim');
    await press('my-work-batch-clear');
    answer();
    await waitFor(() => {
      expect(said()).toMatch(/^Updated: 5\. Not updated: 2\. They are still selected/);
    });
    expect([titles(), chosen()]).toEqual([
      ['Card 2', 'Card 5'],
      [true, true],
    ]);
    expect(made.workspace.problems).toMatchObject([{ action: 'save' }]);
    expect(cards).toHaveBeenCalledOnce();

    patch.mockClear().mockImplementation(write);
    await press('my-work-batch-done');
    await settle();
    expect([patch.mock.calls.length, said(), titles()]).toEqual([2, 'Updated: 2.', []]);
  });

  it('leaves the cards of a board that is read-only, and says how many', async () => {
    const made = await world();
    const read = made.backend.container.bind(made.backend);
    vi.spyOn(made.backend, 'container').mockImplementation(async (id) => ({
      ...(await read(id)),
      permissions: { ...READ_ONLY_PERMISSIONS },
    }));
    const patch = vi.spyOn(made.backend, 'patchCard');
    open(made);
    await list();
    await choose('Late');
    await press('my-work-batch-today');
    await settle();
    expect(said()).toMatch(/^Left as they are: 1\./);
    expect([patch.mock.calls.length, chosen()]).toEqual([0, [true]]);
  });

  it('lets go of what leaves the list, and of all with Escape', async () => {
    await opened();
    await look('due');
    await choose('Late');
    await choose('Nobody');
    await look('unassigned');
    expect(chosen()).toEqual([true]);
    await look('due');
    expect(chosen()).toEqual([false, true]);
    screen.getByTestId('my-work-batch-clear').focus();
    await fireEvent.keyDown(screen.getByTestId('my-work-batch-clear'), { key: 'Escape' });
    await settle();
    expect(chosen()).toEqual([false, false]);
    expect(screen.queryByTestId('my-work-batch')).toBeNull();
    expect(screen.getByRole('link', { name: 'Nobody' })).toHaveFocus();
  });

  it('takes no more cards than may be changed at once', async () => {
    const made = await world();
    const { late } = made;
    const many = Array.from({ length: 201 }, (_, at) => ({ ...late, id: `c-${at}`, snippet: '' }));
    vi.spyOn(made.backend, 'cards').mockResolvedValue(many as never);
    open(made);
    await list();
    await press('my-work-choose-shown');
    expect(screen.getByTestId('my-work-batch-count')).toHaveTextContent('200 selected');
    expect(said()).toBe('Up to 200 cards can be selected at once');
  });
});

describe('the reader’s own day', () => {
  function openPage({ workspace, workspaceId }: TodayMade) {
    return render(MyWorkPage, { props: { workspace, workspaceId, router: new Router('') } });
  }
  const plans = () => screen.getAllByTestId('my-work-plan');
  /** What the browser keeps of plans, as text. */
  const kept = () =>
    Object.keys(localStorage)
      .filter((key) => key.startsWith('fvoci:day-plan:'))
      .map((key) => [key, localStorage.getItem(key) ?? ''] as const);

  it('plans a card at the next free half hour of today, by its identifier alone', async () => {
    const made = await world();
    openPage(made);
    await list();
    await look('due');
    for (const button of plans()) await fireEvent.click(button);
    expect(plans().map((one) => one.getAttribute('aria-label'))).toEqual([
      'Planned today: Late',
      'Planned today: Nobody',
    ]);
    expect(said()).toContain('Nobody is planned today at 12:30');
    await fireEvent.click(firstOf(plans()));
    const [[key, plan] = ['', '']] = kept();
    expect(key).toBe(`fvoci:day-plan:${made.me}:${made.workspaceId}:2026-12-27`);
    const { blocks } = JSON.parse(plan) as { blocks: { refId: string; startMin: number }[] };
    expect(blocks.map(({ startMin }) => startMin)).toEqual([720, 750]);
    expect(blocks[0]?.refId).toBe(made.late.id);
    expect(plan).not.toContain('Late');
  });

  it('says so when today has no half hour left', async () => {
    const made = await world();
    // A quarter to eleven at night in Seoul.
    stopClock({ now: Date.UTC(2026, 11, 27, 13, 45) });
    openPage(made);
    await list();
    await press('my-work-plan');
    expect(said()).toBe('There is no free time long enough for Late');
    expect([kept(), firstOf(plans()).dataset.planned]).toEqual([[], 'false']);
  });

  it('starts the focus timer on a card', async () => {
    const made = await world();
    openPage(made);
    await list();
    await press('my-work-focus');
    await waitFor(() => {
      expect(said()).toBe('Focus started: Late');
    });
    const session = focusSession(made.workspace);
    const target = {
      kind: 'card',
      workspaceId: made.workspaceId,
      containerId: made.boardId,
      refId: made.late.id,
    };
    expect(session?.state).toMatchObject({ status: 'running', phase: 'focus', target });
    expect(session?.titleOf(session.state.target)).toBe('Late');
    // The browser keeps the timer without the title, for whoever opens it next.
    expect(JSON.stringify(localStorage)).toContain(made.late.id);
    expect(JSON.stringify(localStorage)).not.toContain('Late');
    session?.reset();
  });

  it('offers neither where the space is not open to the reader', async () => {
    const made = await world();
    const { info } = made.workspace;
    if (info) made.workspace.info = { ...info, passwordRequired: true };
    openPage(made);
    await list();
    expect(screen.queryByTestId('my-work-plan')).toBeNull();
    expect(screen.queryByTestId('my-work-focus')).toBeNull();
  });
});

describe('the list as a file', () => {
  /** The files saved from here on: the name of each and its bytes. */
  function saving() {
    const files: { name: string; blob: Blob }[] = [];
    let blob = new Blob();
    const createObjectURL = (one: Blob) => {
      blob = one;
      return 'blob:work';
    };
    Object.assign(URL, { createObjectURL, revokeObjectURL: vi.fn() });
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function click(
      this: HTMLAnchorElement,
    ) {
      files.push({ name: this.download, blob });
    });
    return files;
  }
  async function choice(name: RegExp) {
    await fireEvent.keyDown(screen.getByTestId('my-work-export'), { key: 'Enter' });
    return screen.findByRole('menuitem', { name });
  }

  it('saves the cards shown, and no others', async () => {
    const made = await opened();
    const files = saving();
    await look('due');
    await fireEvent.click(cell('overdue'));
    await fireEvent.click(await choice(/CSV/));
    await waitFor(() => {
      expect(files).toHaveLength(1);
    });
    await fireEvent.click(await choice(/calendar/));
    await waitFor(() => {
      expect(files).toHaveLength(2);
    });
    const [csv = '', ics = ''] = await Promise.all(files.map(({ blob }) => blob.text()));
    expect(files.map(({ name }) => name)).toEqual([
      'My work - Overdue & due soon.csv',
      'My work - Overdue & due soon.ics',
    ]);
    const lines = csv.trim().split('\r\n');
    expect(lines).toHaveLength(2);
    expect(lines[1]).toContain('"Late","Doing","2026-12-20","Overdue"');
    expect(ics.match(/^UID:.*$/gm)).toEqual([`UID:${made.late.id}@fvoci`]);
    expect(ics).toContain('DESCRIPTION:Status: Doing');
  });

  it('offers no calendar without a day, and no file without a card', async () => {
    const made = await world();
    await made.backend.patchCard(made.boardId, made.late.id, { deletedProperties: ['due'] });
    open(made);
    await list();
    expect(await choice(/calendar/)).toHaveAttribute('aria-disabled', 'true');
    await fireEvent.input(screen.getByTestId('my-work-search'), { target: { value: 'nothing' } });
    expect(screen.getByTestId('my-work-export')).toBeDisabled();
    expect(screen.getByTestId('my-work-choose-shown')).toBeDisabled();
  });
});
