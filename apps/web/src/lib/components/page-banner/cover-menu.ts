/**
 * The cover's lines in the menu of what the banner dresses (a board's "…", a
 * card's "…"): the host reads them off its banner (`PageBannerHeader`'s
 * `coverMenu`), and offers nothing that would do nothing. Until the banner's
 * chunk and the appearance have both arrived, "Add cover" shows and waits,
 * disabled; a cover that could not be read is not offered to be replaced.
 */
import ImageIcon from '@lucide/svelte/icons/image';
import ImagePlusIcon from '@lucide/svelte/icons/image-plus';
import Trash2Icon from '@lucide/svelte/icons/trash-2';

import type { MenuAction } from '$lib/components/menu/actions.ts';
import { m } from '$lib/i18n/paraglide/messages.js';

/** Where the cover stands: still read, not readable, none, or one shown. */
export type CoverState = 'loading' | 'failed' | 'none' | 'set';

/** What the banner tells its host's menu, and what that menu's lines do with it. */
export interface CoverMenu {
  readonly state: CoverState;
  /** Puts the first cover on, or opens the covers to choose another. */
  add(): void;
  remove(): void;
}

/**
 * The menu's view of a banner that is not there yet, its chunk still on the way: its
 * one line is disabled, so nothing runs what it would do.
 */
export const COVER_LOADING: CoverMenu = {
  state: 'loading',
  add: () => undefined,
  remove: () => undefined,
};

/** "Add cover", or "Change cover" and "Remove cover", as the cover stands. */
export function coverMenuActions(cover: CoverMenu | undefined, separated: boolean): MenuAction[] {
  if (!cover || cover.state === 'failed') return [];
  if (cover.state === 'set') {
    return [
      {
        id: 'change-cover',
        label: m.banner_change_cover(),
        icon: ImageIcon,
        separated,
        run: () => {
          cover.add();
        },
      },
      {
        id: 'remove-cover',
        label: m.banner_menu_remove_cover(),
        icon: Trash2Icon,
        run: () => {
          cover.remove();
        },
      },
    ];
  }
  return [
    {
      id: 'add-cover',
      label: m.banner_add_cover(),
      icon: ImagePlusIcon,
      separated,
      disabled: cover.state === 'loading',
      run: () => {
        cover.add();
      },
    },
  ];
}
