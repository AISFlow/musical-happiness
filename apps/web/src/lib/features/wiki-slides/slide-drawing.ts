/**
 * What a slide draws the mentions, references and embedded blocks of a page
 * from. In a talk a reference is its title, an action button does nothing and
 * a board view changes no card, at any depth, and what an embedded block shows
 * is without its speaker's notes (`withoutNotes`). A question of the notes is
 * shown as its text. A card pressed in a board view opens over the slides, as
 * it does over the page. The links of an embedded block itself (its "Open")
 * lead where they do on the page, and end the talk.
 */
import { readOnlyViews, type BoardViewHost } from '$lib/editor/board-view-read.ts';
import type { ReferenceDrawing } from '$lib/editor/reference-chip.ts';
import type { SyncedBlockHost } from '$lib/editor/synced-block-read.ts';
import type { TransclusionHost } from '$lib/editor/transclusion-read.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import { withoutNotes } from '$lib/logic/speaker-notes.ts';
import { embeddedBodyHosts } from '$lib/state/embedded-body-hosts.ts';
import { embeddedTransclusions } from '$lib/state/embedded-transclusions.svelte.ts';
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
  const { boardViews, syncedBlocks } = embeddedBodyHosts(workspace, wikiId, pageId);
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
    boardViews: readOnlyViews(boardViews),
    transclusions: embeddedTransclusions(workspace).hostFor(pageId, withoutNotes),
    syncedBlocks: syncedBlocks && {
      mount: (place, id, context) =>
        syncedBlocks.mount(place, id, { ...context, roomView: withoutNotes }),
    },
  };
}
