/**
 * The AI assistant of a card or a page (features/ai/AiAssist.svelte): shown
 * only where the workspace has it; one who may only read summarizes and
 * copies, one who may edit also improves, makes a checklist and puts the
 * suggestion in the body. The answer is shown as it comes; what came before a
 * refusal is no suggestion, and nothing of it is offered. And the diary's
 * screens have no way to the assistant at all.
 */
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';

import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import AiAssist from '$lib/features/ai/AiAssist.svelte';
import { offersAssistant, type AiAsk, type Assistant } from '$lib/state/assistant.ts';
import { BackendError } from '$lib/state/index.ts';

afterEach(cleanup);

const TARGET = { kind: 'card', boardId: 'b1', cardId: 'c1' } as const;

/**
 * An assistant that answers each ask with `pieces`, one by one, or refuses
 * with `refusal` after them; `truncated` says the answer stopped at its length.
 */
function assistantOf(
  available: boolean,
  pieces: string[] = ['- [ ] 배포 ', '준비'],
  refusal?: BackendError,
  truncated = false,
): Assistant & { asks: AiAsk[] } {
  const asks: AiAsk[] = [];
  return {
    asks,
    available: () => Promise.resolve(available),
    suggest: (_, ask, onText) => {
      asks.push(ask);
      for (const piece of pieces) onText(piece);
      if (refusal) return Promise.reject(refusal);
      return Promise.resolve({ result: pieces.join(''), model: 'claude-opus-5-5', truncated });
    },
  };
}

async function open(): Promise<void> {
  await fireEvent.click(await screen.findByTestId('ai-assist'));
  await screen.findByTestId('ai-assist-panel');
}

describe('the AI assistant of a card or a page', () => {
  it('is not there where the workspace does not have it', async () => {
    const assistant = assistantOf(false);
    render(AiAssist, { props: { assistant, workspaceId: 'w1', target: TARGET, canEdit: true } });
    await Promise.resolve();
    await Promise.resolve();
    expect(screen.queryByTestId('ai-assist')).toBeNull();
  });

  it('lets one who may only read summarize and copy, and nothing else', async () => {
    const assistant = assistantOf(true);
    const insert = vi.fn(() => Promise.resolve(true));
    render(AiAssist, {
      props: { assistant, workspaceId: 'w1', target: TARGET, canEdit: false, insert },
    });
    await open();
    expect(screen.queryByTestId('ai-assist-improve')).toBeNull();
    expect(screen.queryByTestId('ai-assist-checklist')).toBeNull();
    await fireEvent.click(screen.getByTestId('ai-assist-summarize'));
    await screen.findByTestId('ai-assist-copy');
    expect(screen.queryByTestId('ai-assist-insert')).toBeNull();
    expect(assistant.asks).toEqual([{ target: TARGET, action: 'summarize', prompt: '' }]);
  });

  it('shows the answer as it comes and puts it at the end of the body for one who may edit', async () => {
    const assistant = assistantOf(true);
    const insert = vi.fn((markdown: string) => Promise.resolve(markdown !== ''));
    render(AiAssist, {
      props: { assistant, workspaceId: 'w1', target: TARGET, canEdit: true, insert },
    });
    await open();
    await fireEvent.input(screen.getByTestId('ai-assist-prompt'), {
      target: { value: '배포 일정' },
    });
    await fireEvent.click(screen.getByTestId('ai-assist-checklist'));
    expect((await screen.findByTestId('ai-assist-result')).textContent).toContain(
      '- [ ] 배포 준비',
    );
    await fireEvent.click(await screen.findByTestId('ai-assist-insert'));
    await waitFor(() => {
      expect(insert).toHaveBeenCalledWith('- [ ] 배포 준비');
    });
    expect(await screen.findByRole('status')).toHaveTextContent(/end of the body/);
    expect(assistant.asks[0]).toEqual({ target: TARGET, action: 'checklist', prompt: '배포 일정' });
  });

  it('offers nothing of an answer the model declined, and says so', async () => {
    const assistant = assistantOf(true, ['반쯤'], new BackendError(409, { reason: 'ai_refused' }));
    render(AiAssist, {
      props: {
        assistant,
        workspaceId: 'w1',
        target: TARGET,
        canEdit: true,
        insert: () => Promise.resolve(true),
      },
    });
    await open();
    await fireEvent.click(screen.getByTestId('ai-assist-improve'));
    expect(await screen.findByTestId('ai-assist-problem')).toHaveTextContent(/declined/);
    expect(screen.queryByTestId('ai-assist-result')).toBeNull();
    expect(screen.queryByTestId('ai-assist-copy')).toBeNull();
    expect(screen.queryByTestId('ai-assist-insert')).toBeNull();
  });

  it('says an answer was cut short, and copies a rewrite cut short but never puts it in the body', async () => {
    const assistant = assistantOf(true, ['고친 본문의 앞'], undefined, true);
    render(AiAssist, {
      props: {
        assistant,
        workspaceId: 'w1',
        target: TARGET,
        canEdit: true,
        insert: () => Promise.resolve(true),
      },
    });
    await open();
    await fireEvent.click(screen.getByTestId('ai-assist-improve'));
    expect(await screen.findByTestId('ai-assist-truncated')).toHaveTextContent(
      /length limit.*not put in the body/,
    );
    expect(screen.getByTestId('ai-assist-copy')).toBeInTheDocument();
    expect(screen.queryByTestId('ai-assist-insert')).toBeNull();

    // A checklist cut short is a list of fewer tasks: it may still go in the body.
    await fireEvent.click(screen.getByTestId('ai-assist-checklist'));
    await screen.findByTestId('ai-assist-insert');
    expect(screen.getByTestId('ai-assist-truncated')).not.toHaveTextContent(/not put/);
  });

  it('says so when the suggestion could not be put in the body', async () => {
    const assistant = assistantOf(true);
    render(AiAssist, {
      props: {
        assistant,
        workspaceId: 'w1',
        target: TARGET,
        canEdit: true,
        insert: () => Promise.reject(new Error('the editor did not load')),
      },
    });
    await open();
    await fireEvent.click(screen.getByTestId('ai-assist-summarize'));
    await fireEvent.click(await screen.findByTestId('ai-assist-insert'));
    expect(await screen.findByTestId('ai-assist-problem')).toHaveTextContent(/Copy the suggestion/);
  });

  it('says what the organization has to do where it has no key', async () => {
    const assistant = assistantOf(true, [], new BackendError(503, { reason: 'ai_not_configured' }));
    render(AiAssist, { props: { assistant, workspaceId: 'w1', target: TARGET, canEdit: true } });
    await open();
    await fireEvent.click(screen.getByTestId('ai-assist-summarize'));
    expect(await screen.findByTestId('ai-assist-problem')).toHaveTextContent(/administrator/);
  });
});

describe('where the assistant is offered at all', () => {
  it('is a workspace of an organization, to all but its guests', () => {
    const shared = { id: 'w1', title: 'Team', orgId: 'o1', kind: 'shared' } as const;
    expect(offersAssistant({ ...shared, role: 'admin' })).toBe(true);
    expect(offersAssistant({ ...shared, role: 'member' })).toBe(true);
    expect(offersAssistant({ ...shared, role: 'guest' })).toBe(false);
    expect(offersAssistant({ ...shared, kind: 'personal', role: 'admin' })).toBe(false);
    expect(offersAssistant(undefined)).toBe(false);
  });
});

/** Every file under `dir`. */
function filesIn(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    return statSync(path).isDirectory() ? filesIn(path) : [path];
  });
}

describe('a diary', () => {
  it('has no way to the assistant on any of its screens', () => {
    const root = join(import.meta.dirname, '../../../src');
    const screens = [
      ...filesIn(join(root, 'lib/features/diary')),
      ...filesIn(join(root, 'app')).filter((path) => /[/\\]Diary[^/\\]*\.svelte$/.test(path)),
    ];
    expect(screens.length).toBeGreaterThan(3);
    for (const path of screens) {
      const text = readFileSync(path, 'utf8');
      expect(text, path).not.toMatch(/AiAssist|backend\.assistant|features\/ai\//);
    }
  });
});
