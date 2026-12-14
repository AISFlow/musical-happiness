/**
 * Regression tests for FT-1 editor, title, wobble, and UnlinkedMentions polish:
 * - Zero font-weight wobble across MarkdownSourceEditor, inline-review.css, and WikiWorkbench tabs
 * - Unified 1-row editor footer combining [편집 | 제안] + [리치 편집 | 마크다운 원문] + [코멘트]
 * - CardTitle horizontal focus ring breathing room with matching read/edit vertical padding
 * - UnlinkedMentions disclosure chevron and automatic hiding on blank untitled items
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';

import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import '$lib/editor/BodyEditor.svelte';
import '$lib/features/card/inline-review/InlineReviewHost.svelte';
import CardBacklinks from '$lib/features/card/CardBacklinks.svelte';
import CardBody from '$lib/features/card/CardBody.svelte';
import CardTitle from '$lib/features/card/CardTitle.svelte';
import { inlineReviewChunk } from '$lib/features/card/inline-review-bridge.svelte.ts';
import UnlinkedMentions from '$lib/features/card/knowledge/UnlinkedMentions.svelte';
import type { Knowledge } from '$lib/state/knowledge-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { openFirstBoard } from '../../state/support.ts';

const SRC_ROOT = path.resolve(import.meta.dirname, '../../../src');

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  document.body.replaceChildren();
});

describe('zero-wobble tab and toggle stylesheets', () => {
  function ruleBody(source: string, selector: string): string {
    const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    const match = new RegExp(`${escaped}\\s*\\{([^}]*)\\}`).exec(source);
    if (!match?.[1]) throw new Error(`missing CSS rule for ${selector}`);
    return match[1];
  }

  it('keeps constant font-weight: 500 across resting and active states in MarkdownSourceEditor, inline-review.css, and WikiWorkbench', () => {
    const sourceEditor = readFileSync(
      path.join(SRC_ROOT, 'lib/features/card/MarkdownSourceEditor.svelte'),
      'utf8',
    );
    const choiceBase = ruleBody(sourceEditor, '.choice');
    const choiceActive = ruleBody(sourceEditor, ".choice[aria-pressed='true']");
    expect(choiceBase).toContain('font-weight: 500');
    expect(choiceBase).toContain('border: 1px solid transparent');
    expect(choiceActive).toContain('border-color: var(--border)');
    expect(choiceActive).not.toMatch(/font-weight:\s*600/);

    const reviewCss = readFileSync(
      path.join(SRC_ROOT, 'lib/features/card/inline-review/inline-review.css'),
      'utf8',
    );
    for (const [baseSel, activeSel] of [
      ['.ir-seg-btn', ".ir-seg-btn[aria-pressed='true']"],
      ['.ir-pill-btn', ".ir-pill-btn[aria-expanded='true']"],
      ['.ir-tab', ".ir-tab[aria-selected='true']"],
    ] as const) {
      expect(ruleBody(reviewCss, baseSel)).toContain('font-weight: 500');
      expect(ruleBody(reviewCss, activeSel)).not.toMatch(/font-weight:\s*600/);
    }

    const workbench = readFileSync(path.join(SRC_ROOT, 'app/WikiWorkbench.svelte'), 'utf8');
    expect(ruleBody(workbench, '.tab')).toContain('font-weight: 500');
    expect(ruleBody(workbench, ".tab[aria-selected='true']")).not.toMatch(/font-weight:\s*600/);
  });
});

describe('unified 1-row editor footer', () => {
  it('places edit/suggest, rich/markdown mode switch, and comments toggle on one single inline-review-bar without duplicates', async () => {
    inlineReviewChunk.ensure();
    const { board } = await openFirstBoard();
    const summary = board.cards.find((card) => card.title === 'Alpha');
    if (!summary) throw new Error('missing Alpha card');
    const card = await board.showCard(summary.id);
    const view = render(CardBody, {
      props: { container: board, card, blockId: summary.id },
    });
    try {
      await waitFor(() => {
        expect(screen.getByTestId('card-body')).toHaveAttribute('data-editor', 'ready');
        expect(screen.getByTestId('inline-review-bar')).toBeInTheDocument();
        expect(screen.getByTestId('body-mode-rich')).toBeInTheDocument();
      });

      const bar = screen.getByTestId('inline-review-bar');
      expect(within(bar).getByTestId('review-mode-edit')).toBeInTheDocument();
      expect(within(bar).getByTestId('review-mode-suggest')).toBeInTheDocument();
      expect(within(bar).getByTestId('body-mode-rich')).toBeInTheDocument();
      expect(within(bar).getByTestId('body-mode-source')).toBeInTheDocument();
      expect(within(bar).getByTestId('inline-review-toggle')).toBeInTheDocument();
      expect(screen.getAllByTestId('body-mode-rich')).toHaveLength(1);
      expect(screen.getAllByTestId('body-mode-source')).toHaveLength(1);

      // Switching to Markdown source and back works from the unified bar.
      await fireEvent.click(within(bar).getByTestId('body-mode-source'));
      await tick();
      expect(screen.getByTestId('markdown-source')).toBeInTheDocument();
      expect(within(bar).getByTestId('body-mode-source')).toHaveAttribute('aria-pressed', 'true');

      await fireEvent.click(within(bar).getByTestId('body-mode-rich'));
      await tick();
      expect(screen.queryByTestId('markdown-source')).toBeNull();
      expect(within(bar).getByTestId('body-mode-rich')).toHaveAttribute('aria-pressed', 'true');

      // Entering Suggest mode hides the Markdown switch while keeping the review bar intact.
      await fireEvent.click(within(bar).getByTestId('review-mode-suggest'));
      await tick();
      expect(screen.queryByTestId('body-mode-source')).toBeNull();
      expect(within(bar).getByTestId('inline-review-toggle')).toBeInTheDocument();
    } finally {
      view.unmount();
      board.close();
    }
  });
});

describe('CardTitle alignment and focus breathing room', () => {
  it('gives the editable textarea matching horizontal bleed and vertical padding with read-only headings', async () => {
    const { board } = await openFirstBoard();
    const summary = board.cards.find((card) => card.title === 'Alpha');
    if (!summary) throw new Error('missing Alpha card');
    try {
      const editableView = render(CardTitle, { props: { board, card: summary } });
      const textarea = screen.getByTestId('card-title');
      expect(textarea.tagName).toBe('TEXTAREA');
      expect(textarea.className).toContain('-mx-1.5');
      expect(textarea.className).toContain('w-[calc(100%+0.75rem)]');
      expect(textarea.className).toContain('px-1.5');
      expect(textarea.className).toContain('py-0.5');
      expect(textarea.className).not.toMatch(/(?:^|\s)w-full(?:\s|$)/);
      editableView.unmount();

      board.permissions = { ...board.permissions, canEdit: false };
      const readOnlyView = render(CardTitle, { props: { board, card: summary } });
      const heading = screen.getByTestId('card-title');
      expect(heading.tagName).toBe('H2');
      expect(heading.className).toContain('py-0.5');
      expect(heading.className).toContain('w-full');
      readOnlyView.unmount();
    } finally {
      board.close();
    }
  });
});

describe('UnlinkedMentions disclosure cue and untitled hiding', () => {
  it('hides on blank untitled cards and reappears with a rotating disclosure chevron once titled', async () => {
    const { board, workspace } = await openFirstBoard();
    const untitled = await board.createCard({ title: '' });
    if (!untitled) throw new Error('missing untitled card');
    const view = render(CardBacklinks, {
      props: { workspace, blockId: untitled.id },
    });
    try {
      await waitFor(() => {
        expect(screen.queryByTestId('unlinked-mentions')).toBeNull();
      });

      await board.setCardTitle(untitled.id, 'Architecture Notes');
      const section = await screen.findByTestId('unlinked-mentions');
      const toggle = within(section).getByRole('button');
      expect(toggle).toHaveAttribute('aria-expanded', 'false');
      expect(toggle.className).toContain('text-muted-foreground');
      const chevron = toggle.querySelector('svg');
      expect(chevron).not.toBeNull();
      expect(chevron?.getAttribute('class')).not.toContain('rotate-90');

      await fireEvent.click(toggle);
      await tick();
      expect(toggle).toHaveAttribute('aria-expanded', 'true');
      expect(chevron?.getAttribute('class')).toContain('rotate-90');
    } finally {
      view.unmount();
      board.close();
    }
  });

  it('still renders with the disclosure chevron when title resolution is unavailable in mocks', () => {
    const workspace = {
      info: { id: 'ws-1' },
      containers: [],
      backend: {
        knowledge: {
          unlinkedMentions: vi.fn(() => Promise.resolve([])),
        } as unknown as Knowledge,
      },
      activeContainer: undefined,
      report: vi.fn(),
      onClose: () => vi.fn(),
    } as unknown as Workspace;

    render(UnlinkedMentions, { props: { workspace, blockId: 'mock-id' } });
    const section = screen.getByTestId('unlinked-mentions');
    const toggle = within(section).getByRole('button');
    expect(toggle.querySelector('svg')).not.toBeNull();
  });
});
