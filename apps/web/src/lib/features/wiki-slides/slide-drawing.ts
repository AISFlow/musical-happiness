/**
 * What a slide draws the mentions, references and embedded blocks of a page
 * from, as the page itself does. An action button is shown and does nothing
 * in a talk, and a reference is its title: no press leaves the page by one.
 */
import type { BoardViewHost } from '$lib/editor/board-view-read.ts';
import type { ReferenceDrawing } from '$lib/editor/reference-chip.ts';
import type { SyncedBlockHost } from '$lib/editor/synced-block-read.ts';
import type { TransclusionHost } from '$lib/editor/transclusion-read.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import { embeddedBodyHosts } from '$lib/state/embedded-body-hosts.ts';
import type { PageStore } from '$lib/state/page.svelte.ts';
import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';

export interface SlideDrawing {
  readonly resolveUser: (userId: string) => string;
  readonly references: ReferenceDrawing;
  readonly boardViews: BoardViewHost | undefined;
  readonly transclusions: TransclusionHost | undefined;
  readonly syncedBlocks: SyncedBlockHost | undefined;
}

export function slideDrawing({ wiki, pageId }: PageStore): SlideDrawing {
  const { workspace, wikiId } = wiki;
  const titles = referenceTitles(workspace);
  const { boardViews, transclusions, syncedBlocks } = embeddedBodyHosts(workspace, wikiId, pageId);
  return {
    resolveUser: (userId) => workspace.userName(userId) ?? m['centerPanel.unknown-user'](),
    references: {
      shown: (id) => {
        const linked = titles.of(id);
        if (!linked) return linked;
        const { title, icon, kind } = linked;
        return kind === 'view' ? null : { title, icon, kind };
      },
    },
    boardViews,
    transclusions,
    syncedBlocks,
  };
}
