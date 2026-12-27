/**
 * The commands of the palette, as they are now: what can be made and whether
 * the reader may, the pages of the workspace the backend has and the reader
 * may open (as the sidebar lists them), the views of the board shown, and how
 * the page looks. Each is named in the reader's language and found in any.
 */
import AlignJustifyIcon from '@lucide/svelte/icons/align-justify';
import BookHeartIcon from '@lucide/svelte/icons/book-heart';
import BookOpenIcon from '@lucide/svelte/icons/book-open';
import BookOpenTextIcon from '@lucide/svelte/icons/book-open-text';
import ClockIcon from '@lucide/svelte/icons/clock';
import FilePlusIcon from '@lucide/svelte/icons/file-plus';
import HistoryIcon from '@lucide/svelte/icons/history';
import KeyboardIcon from '@lucide/svelte/icons/keyboard';
import LayoutGridIcon from '@lucide/svelte/icons/layout-grid';
import ListChecksIcon from '@lucide/svelte/icons/list-checks';
import MonitorIcon from '@lucide/svelte/icons/monitor';
import MoonIcon from '@lucide/svelte/icons/moon';
import ReceiptIcon from '@lucide/svelte/icons/receipt';
import Rows2Icon from '@lucide/svelte/icons/rows-2';
import Rows4Icon from '@lucide/svelte/icons/rows-4';
import ScrollTextIcon from '@lucide/svelte/icons/scroll-text';
import SproutIcon from '@lucide/svelte/icons/sprout';
import SquarePenIcon from '@lucide/svelte/icons/square-pen';
import SunIcon from '@lucide/svelte/icons/sun';
import TargetIcon from '@lucide/svelte/icons/target';
import WaypointsIcon from '@lucide/svelte/icons/waypoints';

import { m } from '$lib/i18n/paraglide/messages.js';
import { locales } from '$lib/i18n/paraglide/runtime.js';
import type { CreateKind } from '$lib/logic/command-palette-create.ts';
import { isOwnSpace } from '$lib/state/backend.ts';
import { isGuest } from '$lib/state/people.ts';
import { readerIn } from '$lib/state/reader-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import type { Hub, PaletteCommand, PaletteHost } from './palette-host.ts';
import type { KindAccess } from './write-access.svelte.ts';

type Locale = (typeof locales)[number];
type Words = (inputs?: Record<string, never>, options?: { locale?: Locale }) => string;

/** A label and all it is found by: itself in each language, and the other words for it there. */
function named(
  label: (locale?: Locale) => string,
  words?: Words,
): Pick<PaletteCommand, 'label' | 'names'> {
  const others = locales.flatMap((locale) => [
    label(locale),
    ...(words?.({}, { locale }).split(',') ?? []).map((word) => word.trim()),
  ]);
  return { label: label(), names: [label(), ...others] };
}

const inLocale = (locale: Locale | undefined): { locale?: Locale } => (locale ? { locale } : {});
const said =
  (message: Words) =>
  (locale?: Locale): string =>
    message({}, inLocale(locale));

const CREATES: Record<CreateKind, { label: Words; words: Words; icon: PaletteCommand['icon'] }> = {
  card: { label: m.command_new_card, words: m.command_words_card, icon: SquarePenIcon },
  page: { label: m.command_new_page, words: m.command_words_page, icon: FilePlusIcon },
  journal_entry: {
    label: m.command_new_entry,
    words: m.command_words_entry,
    icon: ScrollTextIcon,
  },
  expense: { label: m.command_new_expense, words: m.command_words_expense, icon: ReceiptIcon },
};

/** Said beside what cannot be made: that it is being asked, or why not. */
function refusal(access: KindAccess): string | undefined {
  if (access === 'asking') return m.command_checking();
  if (access === 'none') return m.command_read_only();
  return access === 'failed' ? m.command_unchecked() : undefined;
}

/** A kind to make: offered while there is a place for it, run once the reader may write in one. */
export function createCommand(
  kind: CreateKind,
  access: KindAccess,
  run: () => void,
): PaletteCommand {
  const { label, words, icon } = CREATES[kind];
  const note = refusal(access);
  const id = `create-${kind}`;
  return { id, group: 'create', ...named(said(label), words), icon, note, disabled: !!note, run };
}

const HUBS: Record<Hub, { label: Words; words: Words; icon: PaletteCommand['icon'] }> = {
  today: { label: m.today_hub_title, words: m.command_words_today, icon: SunIcon },
  'my-work': { label: m.command_my_work, words: m.command_words_my_work, icon: ListChecksIcon },
  time: { label: m.time_title, words: m.command_words_time, icon: ClockIcon },
  library: { label: m.shell_library, words: m.command_words_library, icon: BookOpenIcon },
  graph: { label: m.shell_graph, words: m.command_words_graph, icon: WaypointsIcon },
  routines: { label: m.shell_routines, words: m.command_words_routines, icon: SproutIcon },
  goals: { label: m.shell_goals, words: m.command_words_goals, icon: TargetIcon },
  reader: { label: m.shell_reader, words: m.command_words_reader, icon: BookOpenTextIcon },
  catalog: { label: m.shell_catalog, words: m.command_words_catalog, icon: BookHeartIcon },
};

/** The pages there are for this reader: those the sidebar lists, by the same rules. */
export function hubsOf(workspace: Workspace): Hub[] {
  const { backend, info } = workspace;
  const guest = isGuest(workspace);
  const there: Record<Hub, boolean> = {
    today: true,
    'my-work': true,
    time: backend.time !== undefined,
    library: backend.library !== undefined && !guest,
    graph: backend.graph !== undefined && !isOwnSpace(info),
    routines: backend.routines !== undefined && !guest,
    goals: backend.goals !== undefined && !guest,
    reader: readerIn(backend, info) !== undefined,
    catalog: backend.catalogs !== undefined && !guest,
  };
  return (Object.keys(HUBS) as Hub[]).filter((hub) => there[hub]);
}

function hubCommands(host: PaletteHost): PaletteCommand[] {
  return hubsOf(host.workspace).map((hub) => ({
    id: `go-${hub}`,
    group: 'go',
    ...named(said(HUBS[hub].label), HUBS[hub].words),
    icon: HUBS[hub].icon,
    href: host.href({ hub }),
    run: () => {
      host.go({ hub });
    },
  }));
}

/** The views of the board shown, but where another container is. */
function viewCommands(host: PaletteHost): PaletteCommand[] {
  const board = host.workspace.board;
  if (!board || board.boardId !== host.shownId) return [];
  return board.orderedViews.map((view) => {
    const goal = { boardId: board.boardId, viewId: view.id };
    const title = view.title || m['Sidebar.untitled-view']();
    return {
      id: `view-${view.id}`,
      group: 'views',
      ...named((locale) => m.command_view({ title }, inLocale(locale))),
      icon: LayoutGridIcon,
      href: host.href(goal),
      run: () => {
        host.go(goal);
      },
    };
  });
}

const THEMES = [
  {
    theme: 'light',
    label: m.shell_settings_theme_light,
    words: m.command_words_theme_light,
    icon: SunIcon,
  },
  {
    theme: 'dark',
    label: m.shell_settings_theme_dark,
    words: m.command_words_theme_dark,
    icon: MoonIcon,
  },
  {
    theme: 'auto',
    label: m.shell_settings_auto,
    words: m.command_words_theme_auto,
    icon: MonitorIcon,
  },
] as const;

const DENSITIES = [
  {
    density: 'compact',
    label: m.shell_settings_density_compact,
    words: m.command_words_density_compact,
    icon: Rows4Icon,
  },
  {
    density: 'comfortable',
    label: m.shell_settings_density_comfortable,
    words: m.command_words_density_comfortable,
    icon: Rows2Icon,
  },
  {
    density: 'auto',
    label: m.shell_settings_auto,
    words: m.command_words_density_auto,
    icon: AlignJustifyIcon,
  },
] as const;

/** How the page looks, kept in the account's settings: shown at once, and taken back if refused. */
function lookCommands({ workspace, close }: PaletteHost): PaletteCommand[] {
  const { settings } = workspace;
  const set = (patch: Parameters<Workspace['changeSettings']>[0]) => (): void => {
    close();
    void workspace.changeSettings(patch);
  };
  const themes = THEMES.map(({ theme, label, words, icon }): PaletteCommand => ({
    id: `theme-${theme}`,
    group: 'look',
    ...named((locale) => m.command_theme({ name: said(label)(locale) }, inLocale(locale)), words),
    icon,
    note: settings.theme === theme ? m.command_current() : undefined,
    run: set({ theme }),
  }));
  const densities = DENSITIES.map(({ density, label, words, icon }): PaletteCommand => ({
    id: `density-${density}`,
    group: 'look',
    ...named((locale) => m.command_density({ name: said(label)(locale) }, inLocale(locale)), words),
    icon,
    note: settings.density === density ? m.command_current() : undefined,
    run: set({ density }),
  }));
  return [...themes, ...densities];
}

function otherCommands(host: PaletteHost): PaletteCommand[] {
  const shortcuts: PaletteCommand = {
    id: 'shortcuts',
    group: 'more',
    ...named(said(m.shell_shortcuts), m.command_words_shortcuts),
    icon: KeyboardIcon,
    run: host.openShortcuts,
  };
  if (!host.hasRecents) return [shortcuts];
  const clear: PaletteCommand = {
    id: 'clear-recent',
    group: 'more',
    ...named(said(m.command_clear_recent), m.command_words_clear_recent),
    icon: HistoryIcon,
    run: host.clearRecents,
  };
  return [shortcuts, clear];
}

/** Every command but those that make something, in the order of their groups. */
export function plainCommands(host: PaletteHost): PaletteCommand[] {
  return [
    ...hubCommands(host),
    ...viewCommands(host),
    ...lookCommands(host),
    ...otherCommands(host),
  ];
}
