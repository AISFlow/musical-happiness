/**
 * A document the studio does not show (StudioFailed.svelte): for a Hangul
 * document where the server opens none, its newest version is offered as a
 * download, and a version whose bytes cannot be read is said so, not passed
 * over in silence: on the document asked for alone, by the download asked
 * for last.
 */
import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import StudioFailed from '$lib/features/document-studio/StudioFailed.svelte';
import type { StudioDocument } from '$lib/features/document-studio/studio-document.svelte.ts';
import { saveBlob } from '$lib/save.ts';

vi.mock('$lib/save.ts', () => ({ saveBlob: vi.fn() }));

afterEach(() => {
  cleanup();
  vi.mocked(saveBlob).mockClear();
});

/** A document named `a.hwp` whose newest version's bytes `bytes` reads. */
function hangul(bytes: () => Promise<Blob | undefined>): StudioDocument {
  const doc = { name: 'a.hwp', list: { current: { version: 3 } }, source: { bytes } };
  return doc as unknown as StudioDocument;
}

function download(bytes: () => Promise<Blob | undefined>): void {
  render(StudioFailed, { doc: hangul(bytes), reason: 'hangul-off' });
  screen.getByRole('button', { name: 'Download' }).click();
}

describe('the download of a Hangul document the server opens none of', () => {
  it('saves the newest version under its name', async () => {
    const blob = new Blob(['hwp']);
    download(() => Promise.resolve(blob));
    await vi.waitFor(() => {
      expect(saveBlob).toHaveBeenCalledWith(blob, 'a.hwp');
    });
    expect(screen.queryByTestId('studio-download-unread')).toBeNull();
  });

  it('says the file could not be read where its bytes fail', async () => {
    download(() => Promise.reject(new Error('gone')));
    const said = await screen.findByTestId('studio-download-unread');
    expect(said.textContent.trim()).toBe('The file could not be read.');
    expect(saveBlob).not.toHaveBeenCalled();
  });

  it('says so too where no bytes come', async () => {
    download(() => Promise.resolve(undefined));
    expect((await screen.findByTestId('studio-download-unread')).textContent.trim()).toBe(
      'The file could not be read.',
    );
  });
});

/** Once every answer that came is taken: what waits on it has run. */
const settled = () => new Promise((resolve) => setTimeout(resolve, 0));

/** A promise of bytes settled when the test says. */
function deferred() {
  let settle: (blob: Blob | undefined) => void = () => undefined;
  let fail: (error: Error) => void = () => undefined;
  const bytes = new Promise<Blob | undefined>((resolve, reject) => {
    settle = resolve;
    fail = reject;
  });
  return { bytes, settle, fail };
}

describe('a download answered late', () => {
  it('that fails is not said on another document shown in its place', async () => {
    const first = deferred();
    const { rerender } = render(StudioFailed, {
      doc: hangul(() => first.bytes),
      reason: 'hangul-off',
    });
    screen.getByRole('button', { name: 'Download' }).click();
    await rerender({ doc: hangul(() => Promise.resolve(new Blob(['b']))) });
    first.fail(new Error('gone'));
    await settled();
    expect(screen.queryByTestId('studio-download-unread')).toBeNull();
  });

  it('that brings its bytes is saved, though another document was asked for since', async () => {
    const first = deferred();
    const { rerender } = render(StudioFailed, {
      doc: hangul(() => first.bytes),
      reason: 'hangul-off',
    });
    screen.getByRole('button', { name: 'Download' }).click();
    await rerender({ doc: hangul(() => Promise.resolve(undefined)) });
    screen.getByRole('button', { name: 'Download' }).click();
    const blob = new Blob(['first']);
    first.settle(blob);
    await vi.waitFor(() => {
      expect(saveBlob).toHaveBeenCalledWith(blob, 'a.hwp');
    });
  });

  it('after a later one is asked for, is let go: the later one is what is said', async () => {
    const first = deferred();
    const blob = new Blob(['hwp']);
    const asked = [() => first.bytes, () => Promise.resolve(blob)];
    download(() => (asked.shift() ?? (() => Promise.resolve(undefined)))());
    screen.getByRole('button', { name: 'Download' }).click();
    await vi.waitFor(() => {
      expect(saveBlob).toHaveBeenCalledWith(blob, 'a.hwp');
    });
    first.fail(new Error('gone'));
    await settled();
    expect(screen.queryByTestId('studio-download-unread')).toBeNull();
    expect(saveBlob).toHaveBeenCalledOnce();
  });
});
