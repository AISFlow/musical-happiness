/**
 * The papers a canvas refers to (lib/features/canvas/cited-papers.svelte.ts):
 * each is asked for once, whenever its reference comes, by any spelling of its
 * key; and what the reader may no longer see is not kept.
 */
import { expect, it, vi } from 'vitest';

import {
  CitedPapers,
  titleOfReference,
  titlesKnown,
} from '$lib/features/canvas/cited-papers.svelte.ts';
import { BackendError } from '$lib/state/backend.ts';
import type { ChangeListener } from '$lib/state/changes.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { openFirstBoard, settle } from '../../state/support.ts';

/** The library of a reader who may see the papers of `titles`, asked by hand: `answer` answers. */
function openLibrary(titles: Record<string, string>) {
  const asked: string[][] = [];
  const waiting: ((error?: Error) => void)[] = [];
  const listeners = new Set<ChangeListener>();
  const report = vi.fn();
  const resolveCitekeys = (_workspace: string, keys: string[]) => {
    asked.push(keys);
    const items = keys.map((key) => ({ key, item: titles[key] ? { title: titles[key] } : null }));
    return new Promise((resolve, reject) => {
      waiting.push((error) => {
        if (error) reject(error);
        else resolve({ citations: items });
      });
    });
  };
  const watchSelf = (listener: ChangeListener) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  };
  const backend = { library: () => Promise.resolve({ resolveCitekeys }), watchSelf };
  const papers = new CitedPapers({ backend, info: { id: 'w' }, report } as unknown as Workspace);
  const answer = async (error?: Error) => {
    await vi.waitFor(() => {
      expect(waiting).not.toHaveLength(0);
    });
    waiting.shift()?.(error);
    await new Promise((resolve) => setTimeout(resolve, 0));
  };
  const titlesOf = (...keys: string[]) =>
    keys.map((key) => {
      const paper = papers.of(key);
      return paper ? paper.title : paper;
    });
  return { papers, titles, asked, report, answer, titlesOf, listeners };
}

it('asks for a paper that comes while others are asked for, also after one that failed', async () => {
  const { asked, answer, titlesOf, report } = openLibrary({ kim2026: 'One', lee2020: 'Two' });
  expect(titlesOf('Kim2026', 'kim2026')).toEqual([undefined, undefined]);
  await vi.waitFor(() => {
    expect(asked).toEqual([['kim2026']]);
  });
  expect(titlesOf('lee2020', 'KIM2026', 'gone')).toEqual([undefined, undefined, undefined]);
  await answer(new Error('the network is away'));
  expect(report).toHaveBeenCalledOnce();
  await answer();
  expect(titlesOf('kim2026', 'Lee2020', 'gone')).toEqual([null, 'Two', null]);
  expect(asked).toEqual([['kim2026'], ['lee2020', 'gone']]);
});

it('asks again when changes may have been missed, and drops an answer from before', async () => {
  const { papers, titles, asked, answer, titlesOf, listeners } = openLibrary({ kim2026: 'One' });
  const stop = papers.follow();
  titlesOf('kim2026');
  await answer();
  expect(titlesOf('kim2026')).toEqual(['One']);
  // Asked for again, and made private before that is answered: the later answer counts.
  const again = papers.refresh();
  await vi.waitFor(() => {
    expect(asked).toHaveLength(2);
  });
  delete titles.kim2026;
  for (const listener of listeners) listener({ kind: 'resync' });
  await answer();
  await answer();
  await again;
  expect(titlesOf('kim2026')).toEqual([null]);
  expect(asked).toHaveLength(3);
  stop();
  document.dispatchEvent(new Event('visibilitychange'));
  expect([listeners.size, asked.length]).toEqual([0, 3]);
});

it('waits for the title of every page a picture names, and is no picture without one', async () => {
  const { backend, workspace } = await openFirstBoard();
  const papers = new CitedPapers(workspace);
  const answers: ((error?: Error) => void)[] = [];
  vi.spyOn(backend.references, 'resolve').mockImplementation((_, ids) => {
    const found = ids.map((id) => ({ id, kind: 'page', title: `Page ${id}`, containerId: 'c' }));
    return new Promise((resolve, reject) => {
      answers.push((error) => {
        if (error) reject(error);
        else resolve(found as never);
      });
    });
  });
  // One more than are asked for at once.
  const pages = Array.from({ length: 101 }, (_, at) => ({
    ...{ kind: 'reference', targetKind: 'wiki', targetId: `p${String(at)}` },
    ...{ x: 0, y: 0, width: 280, height: 150 },
  })) as Parameters<typeof titleOfReference>[0][];
  const [first, last] = [pages[0], pages[100]];
  if (!first || !last) throw new Error('no pages');
  const told = vi.fn();
  void titlesKnown(pages, papers, workspace).then(told);
  await settle();
  answers[0]?.();
  await settle();
  expect(titleOfReference(first, papers, workspace)).toBe('Page p0');
  expect(told).not.toHaveBeenCalled();
  answers[1]?.();
  await settle();
  expect(told).toHaveBeenCalledOnce();
  expect(titleOfReference(last, papers, workspace)).toBe('Page p100');

  const known = titlesKnown([{ ...first, targetId: 'p101' }], papers, workspace);
  await settle();
  answers[2]?.(new BackendError(503));
  await expect(known).rejects.toThrow('not answered');
});
