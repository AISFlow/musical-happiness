/**
 * A part of a board's share dialog that another feature draws: the board's
 * intake forms and booking pages. The workspace shell (`src/app`) provides it, as a snippet, so
 * that the dialog does not import that feature; outside the shell there is
 * none, and the dialog draws nothing in its place.
 */
import { createContext, type Snippet } from 'svelte';

import type { Container } from '$lib/logic/wire.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

/** What the part is drawn for: a board in its workspace, and which sections the reader may manage. */
export interface BoardShareSection {
  readonly workspace: Workspace;
  readonly board: Container;
  readonly forms: boolean;
  readonly bookings: boolean;
}

const [getSection, setSection, hasSection] = createContext<Snippet<[BoardShareSection]>>();

/**
 * The board whose part is drawn: a board that is no template, for a reader who
 * `manages` it: its admin, who gives its public links, the intake forms and booking pages.
 */
export function sectionBoard(
  container: Container | undefined,
  manages: boolean,
): Container | undefined {
  return manages && container?.kind === 'board' && !container.isTemplate ? container : undefined;
}

/**
 * Which board share sections a reader sees in `ShareDialog`: a board's intake forms and
 * its office-hours booking pages are public links of it, which its admins alone give
 * (`canShare`, as the server's `Share`), outside the own space; a guest hosts no office
 * hours.
 */
export function boardShareAccess(
  container: Container | undefined,
  options: {
    canShare: boolean;
    ownSpace: boolean;
    guest: boolean;
  },
): { board: Container; forms: boolean; bookings: boolean } | undefined {
  const forms = options.canShare && !options.ownSpace;
  const bookings = forms && !options.guest;
  const board = sectionBoard(container, forms);
  return board ? { board, forms, bookings } : undefined;
}

/** Gives the share dialogs inside the caller `section` to draw for a board. */
export function provideBoardShareSection(section: Snippet<[BoardShareSection]>): void {
  setSection(section);
}

/** The part to draw for a board, if the shell provided one. */
export function boardShareSection(): Snippet<[BoardShareSection]> | undefined {
  return hasSection() ? getSection() : undefined;
}
