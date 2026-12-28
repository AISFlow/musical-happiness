/**
 * An article sent on to a wiki or a journal: a page or an entry made where the reader may
 * write and never in a diary, made once whatever becomes of the dialog, and a refusal said
 * with what was written still there.
 */
import { cleanup, fireEvent, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { JOURNAL } from '$lib/api/contract-bounds.ts';
import { MAX_NODES } from '$lib/editor/schema.ts';
import type { SendKind } from '$lib/features/reader/reader-send.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import { BackendError } from '$lib/state/problems.ts';

import { highlight, openArticle, press, second } from './article-fixtures.ts';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

type Opened = Awaited<ReturnType<typeof openArticle>>;

async function openSend(made: Opened) {
  await press('reader-send-open');
  const into = await screen.findByTestId('reader-send-into');
  const offered = () => within(into).getAllByRole<HTMLOptionElement>('option');
  return { ...made, offered: () => offered().map(({ value }) => value) };
}
const isClosed = () =>
  waitFor(() => {
    expect(screen.queryByTestId('reader-send-dialog')).toBeNull();
  });
const escape = () => fireEvent.keyDown(screen.getByTestId('reader-send-dialog'), { key: 'Escape' });
const typeTitle = (value: string) =>
  fireEvent.input(screen.getByTestId('reader-send-title'), { target: { value } });

describe('sending an article', () => {
  it('makes a page of what is picked, never in a diary, and leads to it', async () => {
    const { offered, wiki, backend, onNavigate, ws } = await openSend(await openArticle());
    expect(offered()).toContain(wiki.id);
    expect(offered()).not.toContain('diary');
    await fireEvent.change(screen.getByTestId('reader-send-into'), { target: { value: wiki.id } });
    await typeTitle('Mine');
    const [, other] = within(screen.getByTestId('reader-send-passages')).getAllByRole('checkbox');
    if (other) await fireEvent.click(other);
    screen.getByTestId('reader-send-submit').focus();
    await press('reader-send-submit');
    const go = await screen.findByTestId('reader-send-go');
    // The button pressed is gone: the way on has the focus in its place.
    await waitFor(() => {
      expect(go).toHaveFocus();
    });
    await fireEvent.click(go);
    const [page] = await backend.wiki.pages(wiki.id);
    expect(page?.title).toBe('Mine');
    const body = JSON.stringify((await backend.wiki.page(wiki.id, page?.id ?? '')).body);
    expect(body).toContain('First here.');
    expect(body).toContain('Why first?');
    expect(body).not.toContain('Second there.');
    await waitFor(() => {
      expect(onNavigate).toHaveBeenCalledWith({
        workspaceId: ws,
        wikiId: wiki.id,
        pageId: page?.id,
      });
    });
  });

  it('makes an entry of the summary where nothing is highlighted, and starts anew each time', async () => {
    const { offered, journal, backend } = await openSend(await openArticle([]));
    await press('reader-send-kind-journal_entry');
    expect(offered()).toEqual([journal.id]);
    expect(screen.getByTestId('reader-send-summary')).toHaveTextContent(m.reader_send_summary());
    await typeTitle('X');
    await press('reader-send-submit');
    await screen.findByTestId('reader-send-done');
    const { entries } = await (await backend.journals()).listEntries(journal.id);
    expect(entries.map(({ title }) => title)).toEqual(['X']);
    await escape();
    await isClosed();
    await press('reader-send-open');
    expect(await screen.findByTestId('reader-send-title')).toHaveValue('Title a');
  });

  it('offers nothing to a reader who may write nowhere, and says so', async () => {
    const { backend } = await openArticle();
    vi.spyOn(backend, 'myPermissions').mockRejectedValue(new BackendError(403));
    await press('reader-send-open');
    expect(await screen.findByTestId('reader-send-none')).toHaveTextContent(
      m.reader_send_no_wiki(),
    );
    expect(screen.getByTestId('reader-send-submit')).toBeDisabled();
  });

  it('says a page may have been made where no answer came, and keeps the form', async () => {
    const { backend } = await openSend(await openArticle());
    vi.spyOn(backend.wiki, 'createPage').mockRejectedValue(new BackendError(0));
    await press('reader-send-submit');
    const said = await screen.findByTestId('reader-send-problem');
    const into = screen.getByTestId<HTMLSelectElement>('reader-send-into');
    const title = into.selectedOptions[0]?.textContent ?? '';
    expect(said).toHaveTextContent(m.reader_send_unsure({ title }));
    expect(screen.getByTestId('reader-send-title')).toHaveValue('Title a');
    // An entry was not what may have been made.
    await press('reader-send-kind-journal_entry');
    expect(screen.queryByTestId('reader-send-problem')).toBeNull();
  });

  it('cuts a title to what an entry holds, and has all of it again for a page', async () => {
    const { journal, backend } = await openSend(await openArticle());
    const long = '가'.repeat(JOURNAL.titleMaxChars + 50);
    await typeTitle(long);
    await press('reader-send-kind-journal_entry');
    const cut = long.slice(0, JOURNAL.titleMaxChars);
    expect(screen.getByTestId('reader-send-title')).toHaveValue(cut);
    await press('reader-send-kind-page');
    expect(screen.getByTestId('reader-send-title')).toHaveValue(long);
    await press('reader-send-kind-journal_entry');
    await press('reader-send-submit');
    await screen.findByTestId('reader-send-done');
    const { entries } = await (await backend.journals()).listEntries(journal.id);
    expect(entries.map(({ title }) => title)).toEqual([cut]);
  });

  it('asks before what was written is lost', async () => {
    await openSend(await openArticle());
    await typeTitle('Mine');
    await escape();
    expect(await screen.findByText(m.ui_close_guard_unsaved())).toBeInTheDocument();
  });

  it('sends no more than a page holds, and says what to leave out', async () => {
    const lines = highlight('long', 'a\n'.repeat(MAX_NODES / 2), 0, { endOffset: 11 });
    await openSend(await openArticle([lines, second]));
    expect(screen.getByTestId('reader-send-too-long')).toHaveTextContent(m.reader_send_too_long());
    expect(screen.getByTestId('reader-send-submit')).toBeDisabled();
    const passages = within(screen.getByTestId('reader-send-passages'));
    const [tooMuch] = passages.getAllByRole('checkbox');
    if (tooMuch) await fireEvent.click(tooMuch);
    expect(screen.queryByTestId('reader-send-too-long')).toBeNull();
    expect(screen.getByTestId('reader-send-submit')).toBeEnabled();
  });

  it('joins an open wiki to write in it, which is said before', async () => {
    const made = await openArticle();
    const { backend, wiki } = made;
    const mine = await backend.myPermissions(wiki.id);
    vi.spyOn(backend, 'myPermissions').mockImplementation(async (id) => {
      return id === wiki.id ? { ...mine, canEdit: false, joinPermissions: mine } : mine;
    });
    const join = vi.spyOn(backend, 'joinContainer');
    const create = vi.spyOn(backend.wiki, 'createPage');
    await openSend(made);
    await fireEvent.change(screen.getByTestId('reader-send-into'), { target: { value: wiki.id } });
    expect(screen.getByTestId('reader-send-joins')).toHaveTextContent(m.reader_send_joins());
    expect(join).not.toHaveBeenCalled();
    await press('reader-send-submit');
    await screen.findByTestId('reader-send-done');
    expect(join).toHaveBeenCalledExactlyOnceWith(wiki.id);
    expect(create.mock.invocationCallOrder[0]).toBeGreaterThan(
      join.mock.invocationCallOrder[0] ?? Infinity,
    );
  });
});

describe('an article being sent', () => {
  /** Sent with a title of its own, and made or refused as `answer` is called. */
  async function sending(kind: SendKind = 'page') {
    const made = await openSend(await openArticle());
    const { wiki } = made.backend;
    const createPage = wiki.createPage.bind(wiki);
    let answer: (refusal?: BackendError) => void = () => undefined;
    const answered = new Promise<void>((resolve, reject) => {
      answer = (refusal) => {
        if (refusal) reject(refusal);
        else resolve();
      };
    });
    const create = vi.spyOn(wiki, 'createPage').mockImplementation(async (...of) => {
      await answered;
      return createPage(...of);
    });
    const createEntry = vi.spyOn(await made.backend.journals(), 'createEntry');
    createEntry.mockImplementation(() => answered as Promise<never>);
    await press(`reader-send-kind-${kind}`);
    await typeTitle('Mine');
    await press('reader-send-submit');
    await waitFor(() => {
      expect(create.mock.calls.length + createEntry.mock.calls.length).toBe(1);
    });
    const leave = async () => {
      await fireEvent.click(screen.getByRole('button', { name: m.reader_send_leave() }));
      await isClosed();
    };
    return { ...made, create, leave, answer };
  }

  it('is sent once though the dialog is closed and opened again, and leads to its page', async () => {
    const { create, answer, onNavigate } = await sending();
    // It goes on, title and all: nothing is lost that would have to be asked about.
    await escape();
    await isClosed();
    await press('reader-send-open');
    expect(await screen.findByTestId('reader-send-submit')).toBeDisabled();
    await press('reader-send-submit');
    answer();
    await fireEvent.click(await screen.findByTestId('reader-send-go'));
    await waitFor(() => {
      expect(onNavigate).toHaveBeenCalledOnce();
    });
    expect(create).toHaveBeenCalledOnce();
  });

  it('is shown on its way, and then what came of it, once the article is opened again', async () => {
    const { create, answer, leave, unmount, show } = await sending();
    await leave();
    unmount();
    show();
    await press('reader-send-open');
    expect(await screen.findByTestId('reader-send-going')).toBeInTheDocument();
    expect(screen.queryByTestId('reader-send-submit')).toBeNull();
    answer();
    expect(await screen.findByTestId('reader-send-done')).toBeInTheDocument();
    expect(create).toHaveBeenCalledOnce();
  });

  it('is told of over the article where it ends with the dialog closed, and shown once more', async () => {
    const { answer, leave, store } = await sending();
    await leave();
    answer(new BackendError(403));
    await waitFor(() => {
      expect(store.notice).toBe(m.problem_forbidden());
    });
    await press('reader-send-open');
    expect(await screen.findByTestId('reader-send-problem')).toHaveTextContent(
      m.problem_forbidden(),
    );
    expect(screen.getByTestId('reader-send-submit')).toBeEnabled();
    await fireEvent.click(screen.getByRole('button', { name: m.shared_cancel() }));
    await isClosed();
    await press('reader-send-open');
    await screen.findByTestId('reader-send-into');
    expect(screen.queryByTestId('reader-send-problem')).toBeNull();
  });

  it.each([
    ['journals alone', ['journal']],
    ['wikis as well', ['journal', 'wiki']],
  ])('is still told of as the entry it is, once there are %s to send to', async (_name, kinds) => {
    const { answer, leave, unmount, show, workspace } = await sending('journal_entry');
    await leave();
    unmount();
    workspace.containers = workspace.containers.filter(({ kind }) => kinds.includes(kind));
    answer(new BackendError(0));
    show();
    await press('reader-send-open');
    await screen.findByTestId('reader-send-into');
    const unsure = m.reader_send_unsure({ title: 'Lab' });
    expect(screen.getByTestId('reader-send-problem')).toHaveTextContent(unsure);
    const chosen = screen.getByTestId('reader-send-kind-journal_entry');
    expect(chosen).toHaveAttribute('aria-pressed', 'true');
  });

  it.each([
    ['in its workspace once the reader is left', {}, 1],
    ['to no other account signed in since', { me: { id: 'other' } }, 0],
    ['in no other workspace opened since', { info: { id: 'other' } }, 0],
  ])('is told of %s, where it fails', async (_name, since, times) => {
    const { answer, leave, leaveReader, workspace } = await sending();
    const report = vi.spyOn(workspace, 'report').mockReturnValue(undefined);
    await leave();
    await leaveReader();
    Object.assign(workspace, since);
    const refusal = new BackendError(503);
    answer(refusal);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(report.mock.calls).toEqual(Array(times).fill(['save', refusal]));
  });
});
