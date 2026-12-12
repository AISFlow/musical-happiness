import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { BackendError } from '$lib/state/backend.ts';
import {
  failureOf,
  TRANSFER_STAYS,
  Transfers,
  UploadKept,
  type TransferOptions,
} from '$lib/state/transfers.svelte.ts';

/** A send the test ends by hand: how far it went, and how it ends. */
function held_<T>() {
  let options: TransferOptions | undefined;
  let finish: (value: T) => void = () => undefined;
  let fail: (error: unknown) => void = () => undefined;
  const send = (given: TransferOptions): Promise<T> => {
    options = given;
    return new Promise<T>((resolve, reject) => {
      finish = resolve;
      fail = reject;
    });
  };
  return {
    send,
    get options() {
      if (!options) throw new Error('not sent');
      return options;
    },
    finish: (value: T) => {
      finish(value);
    },
    fail: (error: unknown) => {
      fail(error);
    },
  };
}

const file = (name: string, size = 10): File => new File(['x'.repeat(size)], name);

/** What was said last, as it was then. */
const lastSaid = (transfers: Transfers) => transfers.said.at(-1)?.transfer;

function made() {
  const ends = vi.fn<(error: unknown) => boolean>(() => false);
  const report = vi.fn();
  const shell = { report, ends, info: { id: 'one' } as { id: string } | undefined };
  return { transfers: new Transfers(shell), ends, report, shell };
}

describe('uploads in the stack', () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it('shows how far one is, says only its start and its end, and lets it go a moment after', async () => {
    const { transfers } = made();
    const sending = held_<string>();
    const { done } = transfers.upload({
      file: file('a.txt'),
      send: sending.send,
    });
    expect(transfers.list).toMatchObject([{ kind: 'upload', name: 'a.txt', done: 0, total: 10 }]);
    expect(transfers.said).toMatchObject([{ transfer: { name: 'a.txt', finished: false } }]);
    const started = transfers.said;
    sending.options.onProgress({ sentBytes: 4, totalBytes: 10 });
    expect(transfers.list[0]).toMatchObject({ done: 4, total: 10 });
    // A count that changes is not said.
    expect(transfers.said).toBe(started);
    sending.finish('file-1');
    expect(await done).toBe('file-1');
    expect(transfers.said).toHaveLength(2);
    expect(lastSaid(transfers)).toMatchObject({ name: 'a.txt', finished: true });
    vi.advanceTimersByTime(TRANSFER_STAYS - 1);
    expect(transfers.list).toHaveLength(1);
    vi.advanceTimersByTime(1);
    expect(transfers.list).toEqual([]);
  });

  it('keeps the finished while it is held, and gives them their whole moment once let go', async () => {
    const { transfers } = made();
    let held = false;
    const stop = transfers.holdWhile(() => held);
    const sending = held_<string>();
    const { done } = transfers.upload({ file: file('a.txt'), send: sending.send });
    sending.finish('file-1');
    await done;
    held = true;
    vi.advanceTimersByTime(TRANSFER_STAYS * 3);
    expect(transfers.list).toHaveLength(1);
    held = false;
    transfers.restart();
    vi.advanceTimersByTime(TRANSFER_STAYS - 1);
    expect(transfers.list).toHaveLength(1);
    vi.advanceTimersByTime(1);
    expect(transfers.list).toEqual([]);
    // No more asked once stopped.
    held = true;
    stop();
    const again = held_<string>();
    const next = transfers.upload({ file: file('b.txt'), send: again.send });
    again.finish('file-2');
    await next.done;
    vi.advanceTimersByTime(TRANSFER_STAYS);
    expect(transfers.list).toEqual([]);
  });

  it('keeps a failed one with why until it is dismissed, and sends it again where it may', async () => {
    const { transfers, ends, report } = made();
    let tries = 0;
    const send = (): Promise<string> => {
      tries += 1;
      return tries === 1
        ? Promise.reject(new BackendError(429, { reason: 'too_many_uploads' }))
        : Promise.resolve('file-2');
    };
    const { done } = transfers.upload({
      file: file('b.bin'),
      send,
      retryable: true,
    });
    expect(await done).toBeUndefined();
    expect(transfers.list).toMatchObject([{ failure: 'busy', finished: false }]);
    expect(lastSaid(transfers)).toMatchObject({ failure: 'busy' });
    expect(ends).toHaveBeenCalledOnce();
    // Told in the stack only.
    expect(report).not.toHaveBeenCalled();
    vi.advanceTimersByTime(TRANSFER_STAYS * 10);
    expect(transfers.list).toHaveLength(1);
    transfers.list[0]?.retry?.();
    expect(transfers.list[0]).toMatchObject({ failure: undefined, retry: undefined, done: 0 });
    await vi.waitFor(() => {
      expect(transfers.list[0]).toMatchObject({ finished: true });
    });
    expect(tries).toBe(2);
  });

  it('has no way to send again one that cannot be', async () => {
    const { transfers } = made();
    const send = (): Promise<string> => Promise.reject(new BackendError(0, { detail: 'gone' }));
    await transfers.upload({ file: file('c.png'), send }).done;
    expect(transfers.list).toMatchObject([{ failure: 'network' }]);
    expect(transfers.list[0]?.retry).toBeUndefined();
  });

  it('offers to send again only what sending again may get past', async () => {
    const { transfers } = made();
    const failing = (error: BackendError) => (): Promise<string> => Promise.reject(error);
    const tried = [
      [new BackendError(413, { limit: 2048, reason: 'file_too_large' }), false],
      [
        new BackendError(400, {
          detail: 'name',
          errors: [{ header: 'Upload-Metadata', reason: 'invalid', detail: 'name' }],
        }),
        false,
      ],
      [new BackendError(400, { detail: 'upload timed out waiting for data' }), true],
      [new BackendError(403, { detail: 'not yours' }), false],
      [new BackendError(0, { detail: 'gone' }), true],
      [new BackendError(429, { reason: 'uploads_pending' }), true],
      [new BackendError(500, { detail: 'broken' }), true],
    ] as const;
    for (const [error] of tried) {
      await transfers.upload({ file: file('e.bin'), send: failing(error), retryable: true }).done;
    }
    expect(transfers.list.map((one) => one.retry !== undefined)).toEqual(
      tried.map(([, offered]) => offered),
    );
  });

  it('gives up one that is dismissed under way, and tells nothing of it', async () => {
    const { transfers, ends } = made();
    const sending = held_<string>();
    const { id, done } = transfers.upload({
      file: file('d.txt'),
      send: sending.send,
    });
    const said = transfers.said;
    transfers.dismiss(id);
    expect(sending.options.signal.aborted).toBe(true);
    sending.fail(new BackendError(0, { detail: 'given up' }));
    expect(await done).toBeUndefined();
    expect(transfers.list).toEqual([]);
    expect(transfers.said).toBe(said);
    expect(ends).not.toHaveBeenCalled();
  });

  it('marks one left behind by what it was going up for, and keeps it until dismissed', async () => {
    const { transfers } = made();
    const sending = held_<string>();
    const { id, done } = transfers.upload({
      file: file('e.png'),
      send: sending.send,
    });
    transfers.leave(id);
    expect(sending.options.signal.aborted).toBe(true);
    sending.fail(new BackendError(0, { detail: 'given up' }));
    expect(await done).toBeUndefined();
    expect(transfers.list).toMatchObject([{ failure: 'left' }]);
    expect(lastSaid(transfers)).toMatchObject({ failure: 'left' });
    vi.advanceTimersByTime(TRANSFER_STAYS * 10);
    expect(transfers.list).toHaveLength(1);
  });

  it('says each of those that start or fail at once, in turn, the same words again too', async () => {
    const { transfers } = made();
    const first = held_<string>();
    const second = held_<string>();
    const one = transfers.upload({ file: file('same.txt'), send: first.send });
    const two = transfers.upload({ file: file('same.txt'), send: second.send });
    expect(transfers.said.map(({ transfer }) => [transfer.id, transfer.name])).toEqual([
      [one.id, 'same.txt'],
      [two.id, 'same.txt'],
    ]);
    first.fail(new BackendError(0, { detail: 'no answer' }));
    second.fail(new BackendError(0, { detail: 'no answer' }));
    await Promise.all([one.done, two.done]);
    const failed = transfers.said.slice(2);
    expect(failed.map(({ transfer }) => [transfer.id, transfer.failure])).toEqual([
      [one.id, 'network'],
      [two.id, 'network'],
    ]);
    // Each saying is told from the others, so that a list of them draws each once.
    expect(new Set(transfers.said.map(({ key }) => key)).size).toBe(4);
  });

  it('brings one given up back when what it did could not be taken back, said and kept until dismissed', async () => {
    const { transfers, ends } = made();
    const sending = held_<string>();
    const { id, done } = transfers.upload({
      file: file('late.txt'),
      card: 'card-1',
      send: sending.send,
      retryable: true,
    });
    transfers.dismiss(id);
    expect(transfers.list).toEqual([]);
    sending.fail(new UploadKept(new BackendError(500, { detail: 'down' })));
    expect(await done).toBeUndefined();
    expect(transfers.list).toMatchObject([
      { id, name: 'late.txt', card: 'card-1', failure: 'kept', finished: false },
    ]);
    // Nothing to send again: it is in.
    expect(transfers.list[0]?.retry).toBeUndefined();
    expect(lastSaid(transfers)).toMatchObject({ id, failure: 'kept' });
    expect(ends).not.toHaveBeenCalled();
    vi.advanceTimersByTime(TRANSFER_STAYS * 10);
    expect(transfers.list).toHaveLength(1);
    transfers.dismiss(id);
    expect(transfers.list).toEqual([]);
  });

  it('shows each in the workspace it was started in only', () => {
    const { transfers, shell } = made();
    const never = (): Promise<string> => new Promise(() => undefined);
    transfers.upload({ file: file('here.txt'), send: never });
    shell.info = { id: 'two' };
    transfers.upload({ file: file('there.txt'), send: never });
    expect(transfers.of('one').map((one) => one.name)).toEqual(['here.txt']);
    expect(transfers.of('two').map((one) => one.name)).toEqual(['there.txt']);
    expect(transfers.of(undefined)).toEqual([]);
  });

  it('aborts and purges workspace transfers on dismissWorkspace and all transfers on clear', async () => {
    const { transfers, shell } = made();
    const first = held_<string>();
    const second = held_<string>();
    const one = transfers.upload({ file: file('secret.pdf'), send: first.send });
    shell.info = { id: 'two' };
    const two = transfers.upload({ file: file('shared.pdf'), send: second.send });

    transfers.dismissWorkspace('one');
    expect(first.options.signal.aborted).toBe(true);
    expect(second.options.signal.aborted).toBe(false);
    expect(transfers.list.map((each) => each.name)).toEqual(['shared.pdf']);
    expect(transfers.said.map((each) => each.transfer.name)).toEqual(['shared.pdf']);

    transfers.clear();
    expect(second.options.signal.aborted).toBe(true);
    expect(transfers.list).toEqual([]);
    expect(transfers.said).toEqual([]);
    first.fail(new BackendError(0, { detail: 'aborted' }));
    second.fail(new BackendError(0, { detail: 'aborted' }));
    await Promise.all([one.done, two.done]);
  });

  it('does not resurrect purged uploads via UploadKept after dismissWorkspace or clear (S5)', async () => {
    const { transfers, shell } = made();
    const lockedUpload = held_<string>();
    const sessionUpload = held_<string>();

    const one = transfers.upload({
      file: file('personal-diary.pdf'),
      card: 'card-1',
      send: lockedUpload.send,
      retryable: true,
    });
    shell.info = { id: 'two' };
    const two = transfers.upload({
      file: file('org-spec.pdf'),
      card: 'card-2',
      send: sessionUpload.send,
      retryable: true,
    });

    transfers.dismissWorkspace('one');
    expect(lockedUpload.options.signal.aborted).toBe(true);
    lockedUpload.fail(
      new UploadKept(new BackendError(401, { reason: 'password_sign_in_required' })),
    );
    expect(await one.done).toBeUndefined();
    expect(transfers.list.map((each) => each.name)).toEqual(['org-spec.pdf']);
    expect(transfers.said.map((each) => each.transfer.name)).toEqual(['org-spec.pdf']);

    transfers.clear();
    expect(sessionUpload.options.signal.aborted).toBe(true);
    sessionUpload.fail(new UploadKept(new BackendError(401, { reason: 'unauthenticated' })));
    expect(await two.done).toBeUndefined();
    expect(transfers.list).toEqual([]);
    expect(transfers.said).toEqual([]);
  });
});

describe('an import the server holds', () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  /** An import under way, its runner held by the test, and what `run` gave back. */
  function importing(signal?: AbortSignal) {
    const { transfers, report } = made();
    const running = held_<string>();
    const done = transfers.run('import', 'key', 'boards.fvoci', running.send, { signal });
    const id = transfers.list[0]?.id ?? -1;
    const card = () => transfers.list.find((one) => one.id === id);
    return { transfers, report, running, done, id, card };
  }

  it('is given up by Stop while its bytes are on their way, and tells nothing', async () => {
    const { transfers, report, running, done, id } = importing();
    running.options.onProgress({ sentBytes: 4, totalBytes: 8 });
    transfers.dismiss(id);
    expect(running.options.signal.aborted).toBe(true);
    expect(transfers.list).toEqual([]);
    running.fail(new DOMException('Aborted', 'AbortError'));
    expect(await done).toBeUndefined();
    expect(report).not.toHaveBeenCalled();
  });

  it('cannot be stopped once handed over: it stays, says so, and ends as the server answers', async () => {
    const { transfers, running, done, id, card } = importing();
    running.options.onHeld(true);
    expect(card()?.finishing).toBe(true);
    expect(lastSaid(transfers)?.finishing).toBe(true);

    transfers.dismiss(id);
    expect(running.options.signal.aborted).toBe(false);
    expect(card()?.finishing).toBe(true);

    running.finish('summary');
    expect(await done).toBe('summary');
    expect(card()).toMatchObject({ finished: true, finishing: undefined });
    expect(lastSaid(transfers)?.finished).toBe(true);
  });

  it('is told as a problem when the server it was handed to refuses it', async () => {
    const { transfers, report, running, done } = importing();
    running.options.onHeld(true);
    const refused = new BackendError(422, { detail: 'unreadable' });
    running.fail(refused);
    expect(await done).toBeUndefined();
    expect(report).toHaveBeenCalledWith('import', refused);
    expect(transfers.list).toEqual([]);
  });

  it('is not given up by the dialog that started it while the server holds it', async () => {
    const dialog = new AbortController();
    const { running, done, card } = importing(dialog.signal);
    running.options.onHeld(true);
    dialog.abort();
    expect(running.options.signal.aborted).toBe(false);
    expect(card()?.finishing).toBe(true);
    running.finish('summary');
    expect(await done).toBe('summary');
  });

  it('goes on when its dialog closed while the server held it, through a wait for room too', async () => {
    const dialog = new AbortController();
    const { transfers, running, card, id } = importing(dialog.signal);
    running.options.onHeld(true);
    dialog.abort();
    running.options.onHeld(false);
    expect(running.options.signal.aborted).toBe(false);
    expect(card()?.finishing).toBeUndefined();
    // Given back for room, it can be stopped again: by its card's Stop.
    transfers.dismiss(id);
    expect(running.options.signal.aborted).toBe(true);
    expect(transfers.list).toEqual([]);
  });

  it('keeps what it did on its card for the reader who left it, until dismissed', async () => {
    const { transfers } = made();
    const told = (summary: { entries: number }) => `${String(summary.entries)} entries`;
    const dialog = new AbortController();
    const left = held_<{ entries: number }>();
    const done = transfers.run('import', 'one', 'Export.zip', left.send, {
      signal: dialog.signal,
      told,
    });
    left.options.onHeld(true);
    dialog.abort();
    left.finish({ entries: 3 });
    expect(await done).toEqual({ entries: 3 });
    expect(transfers.list).toMatchObject([{ finished: true, note: '3 entries' }]);
    expect(lastSaid(transfers)?.note).toBe('3 entries');
    transfers.restart();
    await vi.advanceTimersByTimeAsync(TRANSFER_STAYS * 2);
    expect(transfers.list).toHaveLength(1);

    // Its dialog still open, the dialog tells it: the card goes a moment after.
    const watched = held_<{ entries: number }>();
    const seen = transfers.run('import', 'two', 'Two.zip', watched.send, { told });
    watched.options.onHeld(true);
    watched.finish({ entries: 1 });
    await seen;
    expect(transfers.list.at(-1)).toMatchObject({ finished: true, note: undefined });
    await vi.advanceTimersByTimeAsync(TRANSFER_STAYS);
    expect(transfers.list).toHaveLength(1);
  });

  it('is still given up when its workspace closes or the session ends', async () => {
    const { transfers, report, running, done } = importing();
    running.options.onHeld(true);
    transfers.dismissWorkspace('one');
    expect(running.options.signal.aborted).toBe(true);
    expect(transfers.list).toEqual([]);
    running.fail(new DOMException('Aborted', 'AbortError'));
    expect(await done).toBeUndefined();
    expect(report).not.toHaveBeenCalled();
  });
});

describe('an import whose answer was lost once the server held it', () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  const lost = new BackendError(0, { detail: 'no answer' });
  /** A gateway's page in the server's place: no problem of the server's own. */
  const gateway = new BackendError(500);
  const serverOwn = new BackendError(500, { type: '/problems/internal', detail: 'import failed' });

  it.each([
    ['no answer', lost],
    ['a gateway’s answer', gateway],
  ])('stays, as one that may still be going on, after %s', async (_what, error) => {
    const { transfers, report } = made();
    const running = held_<string>();
    const done = transfers.run('import', 'key', 'boards.fvoci', running.send);
    running.options.onHeld(true);
    running.fail(error);
    expect(await done).toBeUndefined();
    expect(report).not.toHaveBeenCalled();
    expect(transfers.list).toMatchObject([
      { name: 'boards.fvoci', unanswered: true, finishing: undefined, finished: false },
    ]);
    expect(lastSaid(transfers)?.unanswered).toBe(true);
    await vi.advanceTimersByTimeAsync(TRANSFER_STAYS * 2);
    expect(transfers.list).toHaveLength(1);
  });

  it('keeps the same file from being imported again until its card is dismissed', async () => {
    const { transfers } = made();
    const running = held_<string>();
    const first = transfers.run('import', 'key', 'boards.fvoci', running.send);
    running.options.onHeld(true);
    running.fail(lost);
    await first;
    const again = held_<string>();
    const begun = vi.fn<(id: number) => void>();
    expect(
      await transfers.run('import', 'key', 'boards.fvoci', again.send, { begun }),
    ).toBeUndefined();
    expect(() => again.options).toThrow('not sent');
    expect(transfers.list).toHaveLength(1);
    // Told which one holds it, for the dialog asked again to say why.
    expect(begun).toHaveBeenCalledWith(transfers.list[0]?.id);

    transfers.dismiss(transfers.list[0]?.id ?? -1);
    expect(transfers.list).toEqual([]);
    void transfers.run('import', 'key', 'boards.fvoci', again.send);
    expect(again.options.signal.aborted).toBe(false);
  });

  it('is a failure, told and gone, when the server answered it, or before it held it', async () => {
    const { transfers, report } = made();
    const answered = held_<string>();
    const first = transfers.run('import', 'one', 'one.fvoci', answered.send);
    answered.options.onHeld(true);
    answered.fail(serverOwn);
    expect(await first).toBeUndefined();
    const before = held_<string>();
    const second = transfers.run('import', 'two', 'two.fvoci', before.send);
    before.fail(lost);
    expect(await second).toBeUndefined();
    expect(report.mock.calls).toEqual([
      ['import', serverOwn],
      ['import', lost],
    ]);
    expect(transfers.list).toEqual([]);
  });

  it('lets the same file be imported again once its card goes with its workspace', async () => {
    const { transfers } = made();
    const running = held_<string>();
    const first = transfers.run('import', 'key', 'boards.fvoci', running.send);
    running.options.onHeld(true);
    running.fail(lost);
    await first;
    transfers.dismissWorkspace('one');
    expect(transfers.list).toEqual([]);
    const again = held_<string>();
    void transfers.run('import', 'key', 'boards.fvoci', again.send);
    expect(again.options.signal.aborted).toBe(false);
  });
});

describe('why an upload failed', () => {
  it.each([
    [new BackendError(0, { detail: 'no answer' }), { failure: 'network' }],
    [
      new BackendError(400, {
        detail: 'the upload filename is too long',
        errors: [{ header: 'Upload-Metadata', reason: 'invalid', detail: 'too long' }],
      }),
      { failure: 'refused' },
    ],
    [new BackendError(400, { detail: 'upload timed out waiting for data' }), { failure: 'failed' }],
    [new BackendError(403, { detail: 'no' }), { failure: 'forbidden' }],
    [new BackendError(403, { reason: 'plan_limit' }), { failure: 'plan' }],
    [new BackendError(404, { detail: 'gone' }), { failure: 'forbidden' }],
    [new BackendError(413, { limit: 5 }), { failure: 'too-large', limit: 5 }],
    [new BackendError(413, { detail: 'big' }), { failure: 'too-large' }],
    [new BackendError(429, { reason: 'too_many_uploads' }), { failure: 'busy' }],
    [new BackendError(429, { reason: 'uploads_busy' }), { failure: 'room' }],
    [new BackendError(429, { reason: 'uploads_pending' }), { failure: 'room' }],
    [new BackendError(429, { reason: 'server_uploads_pending' }), { failure: 'room' }],
    [new BackendError(507, { reason: 'storage_full' }), { failure: 'storage-full' }],
    [new BackendError(500, { detail: 'oops' }), { failure: 'failed' }],
    [new Error('a bug'), { failure: 'failed' }],
  ])('%s', (error, expected) => {
    expect(failureOf(error)).toEqual(expected);
  });
});
