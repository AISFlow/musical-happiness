/**
 * Wave 31B-3 verification suite:
 * - Layout-shift-free loading skeletons and calm retry error states across
 *   Board, Wiki, Journal, and Operator Admin
 * - Grouped 8-domain OperatorNav rail with roving keyboard navigation
 * - Migration Hub stepper completion markers (`data-done`) and calm surfaces
 * - Understated personal-space `SpaceBadge` (no defensive privacy popover)
 * - Canonical `내 공간` normalization, calm non-absolute privacy/operator copy,
 *   and 100% `ko.json`/`en.json` key parity
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';

import JournalLoadingSkeleton from '$lib/features/journal/JournalLoadingSkeleton.svelte';
import OperatorLoadingSkeleton from '$lib/features/operator-admin/OperatorLoadingSkeleton.svelte';
import OperatorNav from '$lib/features/operator-admin/OperatorNav.svelte';
import type { OperatorTabId } from '$lib/features/operator-admin/operator-nav.ts';
import SpaceBadge from '$lib/features/shell/SpaceBadge.svelte';
import BoardLoadingSkeleton from '$lib/features/views/BoardLoadingSkeleton.svelte';
import WikiLoadingSkeleton from '$lib/features/wiki/WikiLoadingSkeleton.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';

import { setup } from '../state/support.ts';

afterEach(cleanup);

const MESSAGES_DIR = path.resolve(import.meta.dirname, '../../messages');

function loadMessages(locale: 'ko' | 'en'): Record<string, string> {
  return JSON.parse(readFileSync(path.join(MESSAGES_DIR, `${locale}.json`), 'utf8')) as Record<
    string,
    string
  >;
}

describe('Wave 31B-3 loading skeletons and calm retry error states', () => {
  it('renders accessible loading skeletons for Board, Wiki, Journal, and Operator Admin', () => {
    render(BoardLoadingSkeleton);
    expect(screen.getByTestId('board-loading-skeleton')).toHaveAttribute('role', 'status');
    expect(screen.getByTestId('board-loading-skeleton')).toHaveTextContent(m.app_loading());
    cleanup();

    render(WikiLoadingSkeleton);
    expect(screen.getByTestId('wiki-loading-skeleton')).toHaveAttribute('role', 'status');
    expect(screen.getByTestId('wiki-loading-skeleton')).toHaveTextContent(m.app_loading());
    cleanup();

    render(JournalLoadingSkeleton);
    expect(screen.getByTestId('journal-loading-skeleton')).toHaveAttribute('role', 'status');
    expect(screen.getByTestId('journal-loading-skeleton')).toHaveTextContent(m.app_loading());
    cleanup();

    render(OperatorLoadingSkeleton, { fullPage: true });
    expect(screen.getByTestId('operator-loading')).toHaveAttribute('role', 'status');
    expect(screen.getByTestId('operator-loading')).toHaveTextContent(m.operator_loading());
  });

  it('offers calm retry CTAs on Wiki and Journal load errors', async () => {
    const retryWiki = vi.fn();
    render(WikiLoadingSkeleton, { onRetry: retryWiki });
    expect(screen.getByTestId('wiki-load-error')).toBeInTheDocument();
    expect(screen.getByRole('alert')).toHaveTextContent(m.app_problem_load());
    await fireEvent.click(screen.getByRole('button', { name: m.app_retry() }));
    expect(retryWiki).toHaveBeenCalledOnce();
    cleanup();

    const retryJournal = vi.fn();
    render(JournalLoadingSkeleton, { onRetry: retryJournal });
    expect(screen.getByTestId('journal-load-error')).toBeInTheDocument();
    expect(screen.getByRole('alert')).toHaveTextContent(m.app_problem_load());
    await fireEvent.click(screen.getByRole('button', { name: m.app_retry() }));
    expect(retryJournal).toHaveBeenCalledOnce();
  });
});

describe('OperatorNav grouped left rail & keyboard navigation', () => {
  it('chunks all 8 operator domains into 3 groups and supports Arrow/Home/End roving selection', async () => {
    const selected: OperatorTabId[] = [];
    const { rerender } = render(OperatorNav, {
      activeTab: 'overview',
      onSelect: (tab: OperatorTabId) => {
        selected.push(tab);
      },
    });

    const nav = screen.getByTestId('operator-nav');
    expect(nav).toHaveAttribute('role', 'tablist');
    expect(nav.querySelectorAll('.operator-nav-group')).toHaveLength(3);
    expect(nav.querySelectorAll('[role="tab"]')).toHaveLength(8);
    expect(screen.getByTestId('operator-tab-overview')).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByTestId('operator-tab-overview')).toHaveAttribute('tabindex', '0');
    expect(screen.getByTestId('operator-tab-subjects')).toHaveAttribute('tabindex', '-1');

    await fireEvent.keyDown(nav, { key: 'ArrowDown' });
    expect(selected.at(-1)).toBe('subjects');

    await rerender({
      activeTab: 'subjects',
      onSelect: (tab: OperatorTabId) => {
        selected.push(tab);
      },
    });
    await fireEvent.keyDown(nav, { key: 'End' });
    expect(selected.at(-1)).toBe('growth');

    await rerender({
      activeTab: 'growth',
      onSelect: (tab: OperatorTabId) => {
        selected.push(tab);
      },
    });
    await fireEvent.keyDown(nav, { key: 'Home' });
    expect(selected.at(-1)).toBe('overview');
  });
});

describe('SpaceBadge and calm i18n normalization', () => {
  it('keeps SpaceBadge understated in personal spaces with zero defensive privacy popover', async () => {
    const { workspace } = setup();
    await workspace.load();
    const own = workspace.workspaces.find((ws) => ws.kind === 'personal');
    if (!own) throw new Error('missing personal workspace');
    await workspace.enter(own.id);

    render(SpaceBadge, { workspace });
    const badge = screen.getByTestId('own-space-badge');
    expect(badge.tagName).toBe('SPAN');
    expect(badge).toHaveAttribute('data-own-space', '');
    expect(screen.queryByTestId('own-space-privacy-popover')).toBeNull();
  });

  it('normalizes 개인 공간 to 내 공간, keeps calm operator/privacy copy, and preserves ko/en parity', () => {
    const ko = loadMessages('ko');
    const en = loadMessages('en');

    expect(Object.keys(ko).sort()).toEqual(Object.keys(en).sort());
    expect(ko.operator_scope_notice).toBe(
      '이 콘솔은 법정 운영 메타데이터만 다루도록 제한되어 있으며, 고객 보드·위키·학습·내 공간·다이어리 본문 열람 기능은 제공하지 않습니다.',
    );
    expect(en.operator_scope_notice).toBe(
      'This console is limited to statutory operational metadata and does not provide access to customer boards, wikis, courses, personal spaces, or diary content.',
    );
    expect(ko.problem_request_too_large).toBeTruthy();
    expect(en.problem_request_too_large).toBeTruthy();
    expect(ko.problem_request_too_large).not.toBe(ko.problem_file_too_large);
    expect(en.problem_request_too_large).not.toBe(en.problem_file_too_large);

    for (const [key, value] of Object.entries(ko)) {
      expect(value, `ko.${key}`).not.toContain('개인 공간');
      expect(value, `ko.${key}`).not.toMatch(
        /원천 차단|5중|완벽하게|기술적으로 열람|FORCE ROW LEVEL|행 수준 보안|플보시/iu,
      );
    }
    for (const [key, value] of Object.entries(en)) {
      expect(value, `en.${key}`).not.toMatch(/technically inaccessible|FORCE ROW LEVEL|5-way/iu);
    }
  });
});
