/**
 * Regression tests for FT-1 editor, title, wobble, and UnlinkedMentions polish:
 * - Zero font-weight wobble across MarkdownSourceEditor, inline-review.css, and WikiWorkbench tabs
 * - Unified container-responsive editor footer combining [Edit | Suggest] + [Rich | Markdown] + [Review (N)]
 * - Single shared FooterHost interface (no duplicate declarations)
 * - CardTitle horizontal focus ring breathing room with matching read/edit vertical padding
 * - UnlinkedMentions disclosure chevron, blank-card suppression without ReferenceTitles.of(), and
 *   preserving disclosure on untitled wiki pages for alias mentions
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
import type { Knowledge, UnlinkedMention } from '$lib/state/knowledge-types.ts';
import { ReferenceTitles } from '$lib/state/reference-titles.svelte.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { openFirstBoard } from '../../state/support.ts';

const SRC_ROOT = path.resolve(import.meta.dirname, '../../../src');

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  document.body.replaceChildren();
});

function ruleBody(source: string, selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const match = new RegExp(`${escaped}\\s*\\{([^}]*)\\}`).exec(source);
  if (!match?.[1]) throw new Error(`missing CSS rule for ${selector}`);
  return match[1];
}

describe('zero-wobble tab and toggle stylesheets', () => {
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

  it('uses container-query compact rules with safe wrapping and shares one FooterHost definition', () => {
    const reviewCss = readFileSync(
      path.join(SRC_ROOT, 'lib/features/card/inline-review/inline-review.css'),
      'utf8',
    );
    expect(ruleBody(reviewCss, '.ir-bar')).toContain('container-type: inline-size');
    expect(ruleBody(reviewCss, '.ir-bar-controls')).toContain('flex-wrap: wrap');
    expect(ruleBody(reviewCss, '.ir-bar-left')).toContain('flex-wrap: nowrap');
    expect(ruleBody(reviewCss, '.ir-bar-right')).toContain('flex-wrap: wrap');
    expect(reviewCss).toContain('@container (max-width: 30rem)');
    expect(reviewCss).not.toContain('@media (max-width: 30rem)');
    expect(reviewCss).toContain('white-space: nowrap');

    const sourceEditor = readFileSync(
      path.join(SRC_ROOT, 'lib/features/card/MarkdownSourceEditor.svelte'),
      'utf8',
    );
    const reviewedBody = readFileSync(
      path.join(SRC_ROOT, 'lib/features/card/ReviewedBody.svelte'),
      'utf8',
    );
    const bridge = readFileSync(
      path.join(SRC_ROOT, 'lib/features/card/inline-review-bridge.svelte.ts'),
      'utf8',
    );
    expect(ruleBody(sourceEditor, '.switch')).toContain('flex-wrap: nowrap');
    expect(sourceEditor).toContain('@container (max-width: 30rem)');
    expect(sourceEditor).not.toContain('@media (max-width: 30rem)');
    expect(bridge).toContain('export interface FooterHost');
    expect(sourceEditor).not.toContain('interface FooterHost');
    expect(reviewedBody).not.toContain('interface FooterHost');
  });
});

describe('unified 1-row editor footer', () => {
  it('places edit/suggest, rich/markdown mode switch, and comments toggle with badge count on one non-wrapping row', async () => {
    inlineReviewChunk.ensure();
    const { board, workspace } = await openFirstBoard();
    const summary = board.cards.find((card) => card.title === 'Alpha');
    if (!summary) throw new Error('missing Alpha card');
    const wsId = workspace.info?.id;
    const inlineComments = await workspace.backend.inlineComments?.();
    if (!wsId || !inlineComments) throw new Error('missing inlineComments backend');
    await inlineComments.createThread(wsId, summary.id, { anchorQuote: 'alpha', body: 'Note 1' });
    await inlineComments.createThread(wsId, summary.id, { anchorQuote: 'beta', body: 'Note 2' });

    const card = await board.showCard(summary.id);
    const view = render(CardBody, {
      props: { container: board, card, blockId: summary.id },
    });
    try {
      await waitFor(() => {
        expect(screen.getByTestId('card-body')).toHaveAttribute('data-editor', 'ready');
        expect(screen.getByTestId('inline-review-bar')).toBeInTheDocument();
        expect(screen.getByTestId('body-mode-rich')).toBeInTheDocument();
        expect(screen.getByTestId('inline-review-toggle').textContent).toContain('2');
      });

      const bar = screen.getByTestId('inline-review-bar');
      const controlsRow = bar.querySelector('.ir-bar-controls');
      expect(controlsRow).not.toBeNull();
      if (!(controlsRow instanceof HTMLElement)) throw new Error('missing controls row');

      const row = within(controlsRow);
      expect(row.getByTestId('review-mode-edit')).toBeInTheDocument();
      expect(row.getByTestId('review-mode-suggest')).toBeInTheDocument();
      expect(row.getByTestId('body-mode-rich')).toBeInTheDocument();
      expect(row.getByTestId('body-mode-source')).toBeInTheDocument();
      expect(row.getByTestId('inline-review-toggle')).toBeInTheDocument();
      expect(screen.getAllByTestId('body-mode-rich')).toHaveLength(1);
      expect(screen.getAllByTestId('body-mode-source')).toHaveLength(1);

      // Switching to Markdown source and back works from the unified bar.
      await fireEvent.click(row.getByTestId('body-mode-source'));
      await tick();
      expect(screen.getByTestId('markdown-source')).toBeInTheDocument();
      expect(row.getByTestId('body-mode-source')).toHaveAttribute('aria-pressed', 'true');

      await fireEvent.click(row.getByTestId('body-mode-rich'));
      await tick();
      expect(screen.queryByTestId('markdown-source')).toBeNull();
      expect(row.getByTestId('body-mode-rich')).toHaveAttribute('aria-pressed', 'true');

      // Entering Suggest mode hides the Markdown switch and places the hint below the controls row.
      await fireEvent.click(row.getByTestId('review-mode-suggest'));
      await tick();
      expect(screen.queryByTestId('body-mode-source')).toBeNull();
      const hint = within(bar).getByTestId('review-mode-suggest-hint');
      expect(controlsRow.contains(hint)).toBe(false);
      expect(row.getByTestId('inline-review-toggle')).toBeInTheDocument();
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

describe('UnlinkedMentions disclosure cue and kind-aware untitled handling', () => {
  function mockKnowledgeWorkspace(
    unlinkedMentions: (wsId: string, blockId: string) => Promise<UnlinkedMention[]> = vi.fn(() =>
      Promise.resolve([]),
    ),
  ) {
    return {
      info: { id: 'ws-1' },
      containers: [],
      backend: {
        knowledge: {
          unlinkedMentions,
        } as unknown as Knowledge,
      },
      activeContainer: undefined,
      report: vi.fn(),
      onClose: () => vi.fn(),
    } as unknown as Workspace;
  }

  it('hides on untitled cards without calling ReferenceTitles.of() and appears with a rotating chevron once titled', async () => {
    const ofSpy = vi.spyOn(ReferenceTitles.prototype, 'of');
    const workspace = mockKnowledgeWorkspace();
    const view = render(UnlinkedMentions, {
      props: { workspace, blockId: 'card-blank', kind: 'card', title: '' },
    });

    expect(screen.queryByTestId('unlinked-mentions')).toBeNull();
    expect(ofSpy).not.toHaveBeenCalled();

    await view.rerender({ workspace, blockId: 'card-blank', kind: 'card', title: '   ' });
    expect(screen.queryByTestId('unlinked-mentions')).toBeNull();
    expect(ofSpy).not.toHaveBeenCalled();

    await view.rerender({
      workspace,
      blockId: 'card-blank',
      kind: 'card',
      title: 'Architecture Notes',
    });
    const section = screen.getByTestId('unlinked-mentions');
    const toggle = within(section).getByRole('button');
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    const chevron = toggle.querySelector('svg');
    expect(chevron).not.toBeNull();
    expect(chevron?.getAttribute('class')).not.toContain('rotate-90');

    await fireEvent.click(toggle);
    await tick();
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    expect(chevron?.getAttribute('class')).toContain('rotate-90');
    expect(ofSpy).not.toHaveBeenCalled();
  });

  it('keeps the disclosure on untitled wiki pages so alias-only pages still surface mentions', async () => {
    const ofSpy = vi.spyOn(ReferenceTitles.prototype, 'of');
    const unlinkedMentions = vi.fn(() =>
      Promise.resolve([
        {
          sourceId: 'src-1',
          sourceKind: 'card' as const,
          sourceTitle: 'Sprint Plan',
          containerId: 'board-1',
          containerTitle: 'Roadmap',
          snippet: 'Check AliasTerm before launch.',
          matchedTerm: 'AliasTerm',
        },
      ]),
    );
    const workspace = mockKnowledgeWorkspace(unlinkedMentions);

    render(UnlinkedMentions, {
      props: { workspace, blockId: 'page-alias-only', kind: 'page', title: '' },
    });

    const section = screen.getByTestId('unlinked-mentions');
    const toggle = within(section).getByRole('button');
    expect(ofSpy).not.toHaveBeenCalled();

    await fireEvent.click(toggle);
    await waitFor(() => {
      expect(unlinkedMentions).toHaveBeenCalledWith('ws-1', 'page-alias-only');
      expect(within(section).getByText('Sprint Plan')).toBeInTheDocument();
      expect(within(section).getByText('AliasTerm')).toBeInTheDocument();
    });
    expect(ofSpy).not.toHaveBeenCalled();
  });

  it('forwards card title and kind through CardBacklinks without calling ReferenceTitles.of() for the target', async () => {
    const { board, workspace } = await openFirstBoard();
    const ofSpy = vi.spyOn(ReferenceTitles.prototype, 'of');
    const untitled = await board.createCard({ title: '' });
    if (!untitled) throw new Error('missing untitled card');
    const view = render(CardBacklinks, {
      props: { workspace, blockId: untitled.id, title: untitled.title },
    });
    try {
      expect(screen.queryByTestId('unlinked-mentions')).toBeNull();
      expect(ofSpy).not.toHaveBeenCalled();

      await view.rerender({ workspace, blockId: untitled.id, title: 'Roadmap Spec' });
      expect(screen.getByTestId('unlinked-mentions')).toBeInTheDocument();
      expect(ofSpy).not.toHaveBeenCalled();
    } finally {
      view.unmount();
      board.close();
    }
  });

  it('invalidates cached mentions and ignores stale in-flight responses when a card is renamed', async () => {
    const alphaMention: UnlinkedMention = {
      sourceId: 'src-alpha',
      sourceKind: 'card',
      sourceTitle: 'Old Note',
      containerId: 'board-1',
      containerTitle: 'Roadmap',
      snippet: 'References Alpha before rename.',
      matchedTerm: 'Alpha',
    };
    const betaMention: UnlinkedMention = {
      sourceId: 'src-beta',
      sourceKind: 'card',
      sourceTitle: 'New Note',
      containerId: 'board-1',
      containerTitle: 'Roadmap',
      snippet: 'References Beta after rename.',
      matchedTerm: 'Beta',
    };
    const gammaMention: UnlinkedMention = {
      sourceId: 'src-gamma',
      sourceKind: 'card',
      sourceTitle: 'Gamma Note',
      containerId: 'board-1',
      containerTitle: 'Roadmap',
      snippet: 'References Gamma latest.',
      matchedTerm: 'Gamma',
    };

    const resolvers: ((mentions: UnlinkedMention[]) => void)[] = [];
    const unlinkedMentions = vi.fn(
      () =>
        new Promise<UnlinkedMention[]>((resolve) => {
          resolvers.push(resolve);
        }),
    );
    const workspace = mockKnowledgeWorkspace(unlinkedMentions);

    const view = render(UnlinkedMentions, {
      props: { workspace, blockId: 'card-rename', kind: 'card', title: 'Alpha' },
    });

    // 1. Load cached mentions for "Alpha".
    await fireEvent.click(within(screen.getByTestId('unlinked-mentions')).getByRole('button'));
    expect(unlinkedMentions).toHaveBeenCalledTimes(1);
    resolvers.shift()?.([alphaMention]);
    await waitFor(() => {
      expect(screen.getByText('Old Note')).toBeInTheDocument();
    });

    // 2. Rename "Alpha" -> "" -> "Beta": cached Alpha mentions are cleared and refetched.
    await view.rerender({ workspace, blockId: 'card-rename', kind: 'card', title: '' });
    expect(screen.queryByTestId('unlinked-mentions')).toBeNull();

    await view.rerender({ workspace, blockId: 'card-rename', kind: 'card', title: 'Beta' });
    const betaToggle = within(screen.getByTestId('unlinked-mentions')).getByRole('button');
    expect(betaToggle).toHaveAttribute('aria-expanded', 'false');
    expect(screen.queryByText('Old Note')).toBeNull();

    // Start in-flight request #2 for "Beta", then rename to "Gamma" before #2 settles.
    await fireEvent.click(betaToggle);
    expect(unlinkedMentions).toHaveBeenCalledTimes(2);
    const resolveBeta = resolvers.shift();

    await view.rerender({ workspace, blockId: 'card-rename', kind: 'card', title: 'Gamma' });
    const gammaToggle = within(screen.getByTestId('unlinked-mentions')).getByRole('button');
    expect(gammaToggle).toHaveAttribute('aria-expanded', 'false');

    // Start request #3 for "Gamma" while #2 is still pending.
    await fireEvent.click(gammaToggle);
    expect(unlinkedMentions).toHaveBeenCalledTimes(3);
    const resolveGamma = resolvers.shift();

    // Stale #2 resolves late: ignored and must not overwrite Gamma or clear loading state.
    resolveBeta?.([betaMention]);
    await tick();
    expect(screen.queryByText('New Note')).toBeNull();

    // Request #3 settles with Gamma's mentions.
    resolveGamma?.([gammaMention]);
    await waitFor(() => {
      expect(screen.getByText('Gamma Note')).toBeInTheDocument();
    });
    expect(screen.queryByText('New Note')).toBeNull();
  });
});
