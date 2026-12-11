/**
 * 1-click source jump handler for FSRS flashcards: navigates to the exact wiki
 * page + section heading, course unit + section heading, board card, or opens
 * a PDF/document attachment directly on its anchored page in `FileViewer`, or
 * a reader's article at the highlight a card was made of.
 */
import { viewing } from '$lib/components/file-viewer/viewing.svelte.ts';
import type { FsrsSourceJump } from '$lib/state/fsrs-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { goToPlace } from './places.ts';
import type { Router } from './router.svelte.ts';

let pendingAnchorCleanup: (() => void) | undefined;

function normalizeAnchor(text: string): string {
  return text.trim().toLowerCase().replace(/\s+/g, ' ');
}

function slugOf(text: string): string {
  return normalizeAnchor(text)
    .replace(/[^\p{L}\p{N}]+/gu, '-')
    .replace(/^-|-$/g, '');
}

function findMatchingHeading(anchor: string): HTMLElement | undefined {
  const wanted = normalizeAnchor(anchor);
  const wantedSlug = slugOf(anchor);
  if (wanted === '') return undefined;
  const headings = document.querySelectorAll<HTMLElement>(
    '.doc-body h1, .doc-body h2, .doc-body h3',
  );
  for (const heading of headings) {
    const text = normalizeAnchor(heading.textContent);
    if (text === wanted || (wantedSlug !== '' && slugOf(text) === wantedSlug)) {
      return heading;
    }
  }
  return undefined;
}

/** Scrolls to the matching `.doc-body` heading once the target page finishes rendering. */
export function scrollToSectionAnchor(anchor: string): void {
  const trimmed = anchor.trim();
  scrollWhenFound(trimmed === '' ? undefined : () => findMatchingHeading(trimmed));
}

/** Scrolls to a reader's highlight (`hl-{id}`) once its article is drawn. */
function scrollToHighlight(anchor: string): void {
  const id = anchor.trim();
  scrollWhenFound(
    id.startsWith('hl-') ? () => document.getElementById(id) ?? undefined : undefined,
  );
}

function scrollWhenFound(find: (() => HTMLElement | undefined) | undefined): void {
  pendingAnchorCleanup?.();
  pendingAnchorCleanup = undefined;
  if (!find) return;

  const focusAndScroll = (heading: HTMLElement): void => {
    const reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    heading.scrollIntoView({ behavior: reduced ? 'auto' : 'smooth', block: 'start' });
    heading.dataset.fsrsAnchorHit = 'true';
    setTimeout(() => {
      if (heading.isConnected) delete heading.dataset.fsrsAnchorHit;
    }, 2000);
  };

  const immediate = find();
  if (immediate) {
    focusAndScroll(immediate);
    return;
  }

  let finished = false;
  const stop = (): void => {
    if (finished) return;
    finished = true;
    observer.disconnect();
    clearTimeout(timer);
    if (pendingAnchorCleanup === stop) pendingAnchorCleanup = undefined;
  };
  const observer = new MutationObserver(() => {
    const hit = find();
    if (hit) {
      stop();
      focusAndScroll(hit);
    }
  });
  observer.observe(document.body, { childList: true, subtree: true, characterData: true });
  const timer = setTimeout(stop, 4000);
  pendingAnchorCleanup = stop;
}

/** Jumps to the verified source returned by `GET /learning/fsrs/cards/{id}/source`. */
export function jumpToFsrsSource(
  workspace: Workspace,
  workspaceId: string,
  router: Router,
  jump: FsrsSourceJump,
): void {
  if (!jump.available || !jump.sourceKind || !jump.targetId) return;

  if (jump.sourceKind === 'file' && jump.containerId) {
    const containerId = jump.containerId;
    const fileId = jump.targetId;
    void viewing.open(
      {
        name: jump.targetTitle || 'file',
        size: jump.fileSize ?? 0,
        read: (signal) =>
          // dropped: bytes unread are the viewer's to say: it shows the file as unreadable
          workspace.backend.fileBytes(containerId, fileId, signal).catch(() => undefined),
        place: { containerId, fileId },
        initialPage: jump.pageNumber ?? undefined,
      },
      () => null,
    );
    return;
  }

  if (jump.sourceKind === 'wiki' && jump.containerId) {
    goToPlace(router, {
      kind: 'page',
      id: jump.targetId,
      containerId: jump.containerId,
      workspaceId,
    });
    if (jump.sectionAnchor) scrollToSectionAnchor(jump.sectionAnchor);
    return;
  }

  if (jump.sourceKind === 'unit' && jump.containerId) {
    goToPlace(router, {
      kind: 'unit',
      id: jump.targetId,
      containerId: jump.containerId,
      workspaceId,
    });
    if (jump.sectionAnchor) scrollToSectionAnchor(jump.sectionAnchor);
    return;
  }

  if (jump.sourceKind === 'card' && jump.containerId) {
    goToPlace(router, {
      kind: 'card',
      id: jump.targetId,
      containerId: jump.containerId,
      workspaceId,
    });
    return;
  }

  if (jump.sourceKind === 'reader') {
    router.go({ kind: 'reader', workspaceId, readerItemId: jump.targetId });
    if (jump.sectionAnchor) scrollToHighlight(jump.sectionAnchor);
    return;
  }

  if (jump.sourceKind === 'paper' && jump.containerId) {
    goToPlace(router, {
      kind: 'container',
      id: jump.containerId,
      containerId: jump.containerId,
      workspaceId,
    });
  }
}
