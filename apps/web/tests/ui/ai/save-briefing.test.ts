/**
 * An answer of the workspace's assistant saved as a wiki page: its body, with the citations
 * a body has (`briefing-page.ts`), and the form that makes the page once (`SaveBriefing`),
 * over the backend in memory; and what the server is sent for it (`api/wikis.ts`).
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { ServerWikis } from '$lib/api/wikis.ts';
import { validateDoc } from '$lib/editor/schema.ts';
import { briefingBody, citedAs } from '$lib/features/ai/briefing-page.ts';
import SaveBriefing from '$lib/features/ai/SaveBriefing.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { WorkspaceAiAskResult } from '$lib/state/assistant.ts';
import { BackendError } from '$lib/state/backend.ts';
import { Offline } from '$lib/state/offline.svelte.ts';
import type { WikiPageDetail } from '$lib/state/wiki-types.ts';

import { setup } from '../../state/support.ts';

afterEach(cleanup);

const BLOCK = '0190a0a0-0000-7000-8000-000000000001';
const REFERENCE = { type: 'reference', attrs: { id: BLOCK } };

function answerOf(answerMarkdown: string, citekey = 'kim2026'): WorkspaceAiAskResult {
  const document = {
    blockId: BLOCK,
    containerId: 'c',
    containerKind: 'board' as const,
    containerTitle: '비공개 보드',
    title: '배포 일정',
    excerpt: '비밀 발췌',
  };
  const paper = { citekey, title: 'Attention', ownerId: 'o', libraryId: 'l', itemKey: 'k' };
  return {
    answerMarkdown,
    citations: [
      { index: 1, ...document },
      { index: 2, ...document, blockId: BLOCK.replace(/1$/, '2'), title: '안 쓴 문서' },
    ],
    papers: [{ index: 3, ...paper, excerpt: '논문 발췌' }],
    model: 'm',
    provider: 'p',
    truncated: false,
  };
}

describe('briefingBody', () => {
  it('cites as a body does, lists what is cited, and names no document', () => {
    const body = briefingBody(
      answerOf('## 요약\n\n**배포**는 14일 [1], 근거 [3] [9].'),
      '참고 문헌',
    );
    expect(validateDoc(body)).toEqual([]);
    const [, line, heading, list] = body.content ?? [];
    expect(line?.content).toEqual([
      { type: 'text', text: '배포', marks: [{ type: 'bold' }] },
      { type: 'text', text: '는 14일 ' },
      REFERENCE,
      { type: 'text', text: ', 근거 ' },
      { type: 'text', text: '[@kim2026]' },
      { type: 'text', text: ' [9].' },
    ]);
    expect(heading?.content).toEqual([{ type: 'text', text: '참고 문헌' }]);
    expect(list?.content?.map((item) => item.content?.[0]?.content?.[0])).toEqual([
      REFERENCE,
      { type: 'text', text: '[@kim2026]' },
    ]);
    const written = JSON.stringify(body);
    for (const secret of ['비공개 보드', '배포 일정', '비밀 발췌', '안 쓴 문서']) {
      expect(written).not.toContain(secret);
    }
  });

  it('leaves code as it is, no link that leads out, and no list where nothing is cited', () => {
    const answer = answerOf('`[1]` [밖](https://evil.example/?q=1) [안](/w/a)\n\n```\n[1]\n```');
    const body = briefingBody(answer, '참고 문헌');
    expect(validateDoc(body)).toEqual([]);
    expect(body.content?.map((node) => node.type)).toEqual(['paragraph', 'codeBlock']);
    const written = JSON.stringify(body);
    expect(written).not.toContain('evil.example');
    expect(written).toContain('"href":"/w/a"');
    expect(written).not.toContain('reference');
  });

  it('names a document without a title as one', () => {
    const [citation] = answerOf('').citations;
    if (!citation) throw new Error('a document is cited');
    const untitled = { of: 'document' as const, ...citation, title: ' ' };
    expect(citedAs(untitled)).toBe(`[[${m.editor_reference_untitled()}]]`);
  });
});

describe('SaveBriefing', () => {
  async function form(answerMarkdown = '답은 이것입니다.') {
    const { workspace, backend, world } = setup();
    await workspace.load();
    const draft = { title: '운영 위키', visibility: 'open' as const };
    const wiki = await backend.wiki.createWiki(world.workspace.id, draft);
    const onSaved = vi.fn();
    const answer = { ...answerOf(answerMarkdown), citations: [] };
    const props = { workspace, answer, question: '배포  일정은?', wikis: [wiki], onSaved };
    const shown = render(SaveBriefing, { props: { ...props, onCancel: vi.fn() } });
    const save = () => fireEvent.click(screen.getByTestId('ai-page-submit'));
    return { ...shown, wiki, wikis: backend.wiki, answer, props, onSaved, save };
  }

  it('makes the page with its body in one request', async () => {
    const made = await form();
    const [create, patch] = [vi.spyOn(made.wikis, 'createPage'), vi.spyOn(made.wikis, 'patchPage')];
    await made.save();
    await waitFor(() => {
      expect(made.onSaved).toHaveBeenCalledTimes(1);
    });
    const body = briefingBody(made.answer, m.ai_page_references());
    expect(create.mock.calls).toEqual([[made.wiki.id, { title: '배포 일정은?', body }]]);
    expect(patch).not.toHaveBeenCalled();
    const [page] = await made.wikis.pages(made.wiki.id);
    expect((await made.wikis.page(made.wiki.id, page?.id ?? '')).body).toEqual(body);
  });

  it.each([
    ['finds the page whose answer was lost, in a form opened anew too', true, 2],
    ['makes the page where the request that was lost made none', false, 1],
  ])('%s', async (_, arrived, pages) => {
    const made = await form();
    const create = made.wikis.createPage.bind(made.wikis);
    vi.spyOn(made.wikis, 'createPage').mockImplementationOnce(async (...sent) => {
      if (arrived) await create(...sent);
      throw new BackendError(0);
    });
    // Another page of the title is not taken for it.
    if (arrived) await create(made.wiki.id, { title: '배포 일정은?' });
    await made.save();
    await screen.findByTestId('ai-page-problem');
    made.unmount();
    render(SaveBriefing, { props: { ...made.props, onCancel: vi.fn() } });
    await made.save();
    await waitFor(() => {
      expect(made.onSaved).toHaveBeenCalledTimes(1);
    });
    const listed = await made.wikis.pages(made.wiki.id);
    expect(listed).toHaveLength(pages);
    expect(made.onSaved.mock.calls[0]?.[0]).toMatchObject({
      body: briefingBody(made.answer, m.ai_page_references()),
    });
  });

  it('takes the reader nowhere once its answer is not the one shown', async () => {
    const made = await form();
    const create = vi.spyOn(made.wikis, 'createPage');
    let arrive = (_page: WikiPageDetail): void => undefined;
    create.mockReturnValueOnce(
      new Promise((resolve) => {
        arrive = resolve;
      }),
    );
    await made.save();
    await made.rerender({ answer: { ...made.answer, answerMarkdown: '다른 답' } });
    arrive({} as WikiPageDetail);
    await waitFor(() => {
      expect(screen.getByTestId('ai-page-submit')).toBeEnabled();
    });
    expect(made.onSaved).not.toHaveBeenCalled();
    expect(screen.queryByTestId('ai-page-problem')).toBeNull();
  });

  it('sends the body with the page', async () => {
    const request = vi.fn((..._sent: unknown[]) => Promise.resolve({}));
    const wikis = new ServerWikis(request as never, vi.fn(), new Offline(vi.fn()), () => '');
    const body = briefingBody(answerOf('답'), '참고 문헌');
    await wikis.createPage('w', { title: 't', body }).catch(() => undefined);
    await wikis.createPage('w', { title: 't', body: null }).catch(() => undefined);
    expect(request.mock.calls.map(([, , sent]) => sent)).toEqual([
      { method: 'POST', json: { title: 't', body } },
      { method: 'POST', json: { title: 't' } },
    ]);
  });
});
