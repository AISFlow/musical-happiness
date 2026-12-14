/** One line of a menu of commands. */
import type { Component } from 'svelte';

import { isApplePlatform } from '$lib/keys.ts';

/**
 * What a line does: `run` as it is chosen, `afterClose` once the menu has closed and given the
 * focus back to what opened it, or both. A line that opens another menu, a picker or a dialog
 * opens it after the close, for that to take the focus from there.
 */
export type MenuAction = MenuLine &
  ({ run: () => void; afterClose?: () => void } | { run?: undefined; afterClose: () => void });

/** How a line of a menu of commands shows, and where it leads. */
interface MenuLine {
  /** Names the line among its siblings; also `data-action` in the markup, for tests. */
  id: string;
  label: string;
  /** What a screen reader says in place of `label`, where the line means more than it shows. */
  ariaLabel?: string;
  icon?: Component<{ class?: string }>;
  /** Shown at the end of the line: a shortcut, a count, the current choice. */
  hint?: string;
  /** Marks the line as the current choice; a link, as the page that is shown. */
  checked?: boolean;
  /** Deleting and the like: drawn in the colour of danger. */
  destructive?: boolean;
  /** A line above this one sets it off from what came before. */
  separated?: boolean;
  /** Names the group this line begins (shown above it, after the line `separated` draws). */
  heading?: string;
  disabled?: boolean;
  /**
   * The line is a link to this address. A click or Enter that asks for a new
   * tab or window (Ctrl, ⌘ or Shift held, the middle button) is the
   * browser's; any other click, and Enter, runs the line in place of following it.
   */
  href?: string;
  /** Commands about the line's thing, at its end, that leave the menu open: moving it, say. */
  tools?: readonly MenuTool[];
}

/**
 * A command at the end of a line, shown as its icon and named by `label`,
 * that leaves the menu open. Its keys run it from its line, where the focus
 * stays, wherever the line goes; the button is for a pointer, and in a sheet
 * also for Tab, the focus then staying with the line's tools.
 */
export interface MenuTool {
  /** Names the tool among its line's; also `data-action` in the markup, for tests. */
  id: string;
  label: string;
  icon: Component<{ class?: string }>;
  /** The keys that run it from its line, as `aria-keyshortcuts` writes them: `Alt+ArrowUp`. */
  keys: string;
  disabled?: boolean;
  run: () => void;
}

/** A click on a link that the page answers itself: the main button, and no key held. */
export function followedHere(event: MouseEvent): boolean {
  return event.button === 0 && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey;
}

/** Whether `keys` (as `aria-keyshortcuts` writes them: `Alt+ArrowUp`) are what was pressed. */
export function shortcutPressed(event: KeyboardEvent, keys: string): boolean {
  const parts = keys.split('+');
  const held = (name: string): boolean => parts.slice(0, -1).includes(name);
  return (
    event.key === parts.at(-1) &&
    event.altKey === held('Alt') &&
    event.ctrlKey === held('Control') &&
    event.metaKey === held('Meta') &&
    event.shiftKey === held('Shift')
  );
}

/** The keys of a line's tools that do something there, for a screen reader to name with it. */
export function lineKeys(action: MenuAction): string | undefined {
  const keys = (action.tools ?? []).flatMap((tool) => (tool.disabled ? [] : [tool.keys]));
  return keys.length > 0 ? keys.join(' ') : undefined;
}

/** A tool's keys in its tooltip: ⌥ on Apple's systems, the arrows drawn. */
export function keysLabel(keys: string): string {
  return keys
    .replace('Alt+', isApplePlatform() ? '⌥' : 'Alt+')
    .replace('ArrowUp', '↑')
    .replace('ArrowDown', '↓');
}

/** Resolves the next enabled sheet menu row for ArrowDown/ArrowUp/Home/End navigation. */
export function nextSheetMenuItem(list: HTMLElement, key: string): HTMLElement | null {
  const items = [
    ...list.querySelectorAll<HTMLElement>('[role="menuitem"]:not([data-line-tool]):not(:disabled)'),
  ];
  if (items.length === 0) return null;
  const active = document.activeElement;
  let current = active instanceof HTMLElement ? items.indexOf(active) : -1;
  if (current === -1 && active instanceof HTMLElement) {
    const row = active.closest('li');
    if (row) current = items.findIndex((item) => item.closest('li') === row);
  }
  if (key === 'Home') return items[0] ?? null;
  if (key === 'End') return items.at(-1) ?? null;
  if (current === -1) return (key === 'ArrowDown' ? items[0] : items.at(-1)) ?? null;
  return items[(current + (key === 'ArrowDown' ? 1 : -1) + items.length) % items.length] ?? null;
}
