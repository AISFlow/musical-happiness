/**
 * The studios a body's `/` opens, for a page that draws bodies (a board's
 * card dialog, a wiki's page): an opener of each, whose `show` goes to the
 * body's editors (`slashFor`, spread onto the body: `academic`, `filing` of
 * BodyEditor), each told of every editor made for a body (`adopt`), and
 * drawn by BodyStudiosHost. Only the openers are here: each studio's code is
 * fetched when it first opens. Both studios belong to the secret accounting
 * data module: a body offers them only in a workspace whose organization the
 * server's operator turned it on for.
 */
import type { Editor } from '@tiptap/core';

import { AcademicStudioOpener } from '$lib/features/academic/opener.svelte.ts';
import { FilingCompareOpener } from '$lib/features/filing-compare/opener.svelte.ts';

/** What a body's `/` offers to open, as the body's props; none where they are off. */
export interface StudioSlash {
  academic?: AcademicStudioOpener['show'] | undefined;
  filing?: FilingCompareOpener['show'] | undefined;
}

export class BodyStudios {
  readonly academic = new AcademicStudioOpener();
  readonly filing = new FilingCompareOpener();

  /** The studios a body's `/` offers, `secret` saying whether the module is on. */
  readonly slashFor = (secret: boolean): StudioSlash =>
    secret
      ? { academic: this.academic.show, filing: this.filing.show }
      : { academic: undefined, filing: undefined };

  /** Tells every studio that `editor` is the editor of `body` now. */
  readonly adopt = (body: string, editor: Editor): void => {
    this.academic.adopt(body, editor);
    this.filing.adopt(body, editor);
  };
}
