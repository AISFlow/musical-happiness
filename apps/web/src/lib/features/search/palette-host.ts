/**
 * The commands of the palette, and what they reach of the app by who opens the
 * search (`PaletteHost`): its pages, by the router, and what it keeps of the
 * places opened last. Types alone, so that the shell that says them fetches
 * none of the palette.
 */
import type { Component } from 'svelte';

import type { Container } from '$lib/logic/wire.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

/** The pages of the workspace, and the reader's own, a command goes to. */
export type Hub =
  | 'today'
  | 'learning-today'
  | 'reviews-today'
  | 'my-work'
  | 'time'
  | 'library'
  | 'graph'
  | 'routines'
  | 'goals'
  | 'reader'
  | 'catalog'
  | 'migrate';

/**
 * Where a command goes: a page, a view of the board shown, or a tab of the course or of the
 * trip shown (none: its first), what is open there staying open.
 */
export type PaletteGoal =
  | { readonly hub: Hub }
  | { readonly boardId: string; readonly viewId: string }
  | {
      readonly courseId: string;
      readonly courseTab: 'schedule' | 'meetings' | 'exams' | undefined;
      readonly unitId: string | undefined;
    }
  | {
      readonly tripId: string;
      readonly tripTab: 'map' | 'money' | undefined;
      readonly tripNote: string | undefined;
    };

/** A thing made in the palette, and where it is: what `open` goes to. */
export interface Made {
  readonly kind: 'card' | 'page' | 'journal_entry' | 'trip';
  readonly id: string;
  readonly containerId: string;
}

export interface PaletteHost {
  readonly workspace: Workspace;
  /** The board, wiki, course, journal or trip on the page: what is made goes there first. */
  readonly shownId: string | undefined;
  /** What the address has open of it: the unit of a course, the note of a trip. */
  readonly shownPart?: string | undefined;
  /** The tab of the course on the page, but for its units: there, though nothing is in it yet. */
  readonly shownTab?: 'schedule' | 'meetings' | 'exams' | undefined;
  readonly titleOf: (container: Container) => string;
  readonly href: (goal: PaletteGoal) => string;
  /** Closes the search, then goes. */
  readonly go: (goal: PaletteGoal) => void;
  readonly open: (made: Made) => void;
  readonly openShortcuts: () => void;
  /** Closes the search, the focus going back to where it was. */
  readonly close: () => void;
  /** Whether anything opened last here is shown, and so can be forgotten. */
  readonly hasRecents: boolean;
  /** Forgets what this reader opened last in this workspace, and in no other. */
  readonly clearRecents: () => void;
}

/** In the order they are listed. */
export const COMMAND_GROUPS = ['create', 'go', 'views', 'look', 'more'] as const;
export type CommandGroup = (typeof COMMAND_GROUPS)[number];

export interface PaletteCommand {
  readonly id: string;
  readonly group: CommandGroup;
  readonly label: string;
  /** What finds it: its label, its name in each language, other words for it. */
  readonly names: readonly string[];
  readonly icon: Component<{ class?: string }>;
  /** Where it goes, for one that only goes: opened in a new tab as a link is. */
  readonly href?: string | undefined;
  /** Said after the label: that it is what is set now, or why it cannot be run. */
  readonly note?: string | undefined;
  /** Nothing the reader may do here, or not known yet. */
  readonly disabled?: boolean | undefined;
  readonly run: () => void;
}
