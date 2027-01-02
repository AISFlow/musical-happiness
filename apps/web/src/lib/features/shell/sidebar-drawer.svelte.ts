/**
 * The sidebar slid in over the page (`SidebarState.drawerOpen`, where the layout has a
 * drawer): the focus it takes as it comes out and gives back to what opened it, the back
 * button and Escape that close it, and what waits for it to close before it opens
 * something over the page (`DrawerHandoff`). Made with `AppShell`, whose effects these are.
 */
import { onDestroy } from 'svelte';

import { focusRevealed, Opener } from '$lib/focus.ts';
import { closeOnBack } from '$lib/layout/back.svelte.ts';

import { DrawerHandoff, otherOverlayOpen } from './drawer-handoff.ts';
import type { SidebarState } from './sidebar-state.svelte.ts';

export class SidebarDrawer {
  readonly #sidebar: SidebarState;
  readonly #isDrawer: () => boolean;
  readonly #panel: () => HTMLElement | null;
  readonly #opener = new Opener();
  readonly #handoff = new DrawerHandoff();
  /** Whether it is out over the page. */
  readonly out = $derived.by(() => this.#isDrawer() && this.#sidebar.drawerOpen);

  constructor(sidebar: SidebarState, isDrawer: () => boolean, panel: () => HTMLElement | null) {
    this.#sidebar = sidebar;
    this.#isDrawer = isDrawer;
    this.#panel = panel;
    $effect(() => {
      if (!isDrawer()) this.close();
    });
    closeOnBack(
      () => this.out,
      () => {
        this.close();
      },
    );
    $effect(() => {
      if (!this.out) return;
      focusRevealed(panel(), { preventScroll: true });
      return () => {
        const from = this.#opener.take();
        const lost = document.activeElement;
        if (!from) return;
        if (lost === null || lost === document.body || panel()?.contains(lost)) focusRevealed(from);
      };
    });
    onDestroy(() => void this.#handoff.cancel());
  }

  open(event: Event): void {
    this.#handoff.cancel();
    this.#opener.remember(event);
    this.#sidebar.drawerOpen = true;
  }

  close(): void {
    this.#sidebar.drawerOpen = false;
  }

  /** Closes the drawer, then does `then` (`DrawerHandoff`) unless something else was
   * opened while it waited; at once where the drawer is not out. */
  afterClosed(then: () => void): void {
    this.#handoff.cancel();
    if (!this.out) {
      then();
      return;
    }
    this.#handoff.start(
      () => {
        this.close();
      },
      () => {
        if (!otherOverlayOpen()) then();
      },
    );
  }

  /** Escape gives up what waits for the drawer, or closes it from within; whether it was the drawer's. */
  escape(event: KeyboardEvent): boolean {
    if (this.#handoff.pending) {
      event.preventDefault();
      this.#handoff.cancel();
      return true;
    }
    if (!this.out || event.defaultPrevented) return false;
    if (event.target instanceof Node && this.#panel()?.contains(event.target)) {
      event.preventDefault();
      this.close();
    }
    return true;
  }
}
