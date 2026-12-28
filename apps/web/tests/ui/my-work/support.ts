/**
 * The page of the reader's work as its tests open it: on a day that stands still, at a height
 * of ten rows, over the first board with three cards of its own.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, vi } from 'vitest';

import MyWorkScreen from '$lib/features/my-work/MyWorkScreen.svelte';
import type { Card } from '$lib/logic/wire.ts';
import { BackendError } from '$lib/state/backend.ts';

import MyWorkPage from '../../../src/app/MyWorkPage.svelte';
import { Router } from '../../../src/app/router.svelte.ts';
import { OWNER, settle, STATUS } from '../../state/support.ts';
import { makeToday, stopClock, type TodayMade } from '../today/support.ts';

export const ROW = 40;

beforeEach(() => {
  stopClock();
  // jsdom lays nothing out: a page of ten rows, more than most of these tests have.
  vi.spyOn(Element.prototype, 'clientHeight', 'get').mockReturnValue(10 * ROW);
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockReturnValue(ROW);
});
afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

/** Sunday the 27th: a card of the reader's that is late, one of nobody's and one that is done. */
export async function world(): Promise<TodayMade & { me: string; late: Card }> {
  const made = await makeToday();
  const seeded = (await made.backend.cards(made.boardId)).map(({ id }) => id);
  await made.backend.batchDeleteCards(made.boardId, seeded);
  const late = await made.addCard('Late', '2026-12-20', { [STATUS]: 'doing' });
  await made.addCard('Nobody', '2026-12-28', { [OWNER]: '' });
  await made.addCard('Finished', '2026-12-01', { [STATUS]: 'done' });
  await settle();
  return { ...made, me: made.workspace.me?.id ?? '', late };
}

export const onOpenCard = vi.fn();
export function open({ workspace, workspaceId }: TodayMade) {
  const hrefOf = (boardId: string, cardId: string) => `/${boardId}/${cardId}`;
  return render(MyWorkScreen, { props: { workspace, workspaceId, hrefOf, onOpenCard } });
}
/** The page as the app has it: with the reader's plan and focus timer. */
export function openPage({ workspace, workspaceId }: TodayMade) {
  return render(MyWorkPage, { props: { workspace, workspaceId, router: new Router('') } });
}
export const list = () => screen.findByTestId('my-work-list');
/** The page opened over the world, its cards shown. */
export async function opened() {
  const made = await world();
  const { unmount } = open(made);
  await list();
  return { ...made, unmount };
}
export const titles = () =>
  screen.queryAllByTestId('my-work-title').map((one) => one.textContent.trim());
export const groups = () =>
  screen.queryAllByTestId('my-work-group').map((one) => one.textContent.trim());
export const look = (lens: string) => fireEvent.click(screen.getByTestId(`my-work-lens-${lens}`));
export const press = (testId: string) => fireEvent.click(screen.getByTestId(testId));
export const chosen = () =>
  screen.getAllByTestId('my-work-choose').map((one) => one.getAttribute('aria-checked') === 'true');
export const choose = (title: string) =>
  fireEvent.click(screen.getByRole('checkbox', { name: `Select ${title}` }));
export const said = () => screen.getByTestId('my-work-said').textContent;
/** A line of the menu of files, once it is open. */
export async function exportLine(name: RegExp): Promise<HTMLElement> {
  await fireEvent.keyDown(screen.getByTestId('my-work-export'), { key: 'Enter' });
  return screen.findByRole('menuitem', { name });
}
/** The files saved from here on: the name of each and its bytes. */
export function savedFiles(): { name: string; blob: Blob }[] {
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
export function firstOf<T>([first]: readonly T[]): T {
  if (first === undefined) throw new Error('there is none');
  return first;
}
export const refused = (status: 0 | 400 | 401 | 404 | 409 | 500 | 503) =>
  new BackendError(status, { detail: 'refused' });
/** An answer that comes when the test lets it. */
export function held(): { answer: () => void; asked: Promise<void> } {
  let settled: () => void = () => undefined;
  const asked = new Promise<void>((resolve) => (settled = resolve));
  const answer = () => {
    settled();
  };
  return { answer, asked };
}
