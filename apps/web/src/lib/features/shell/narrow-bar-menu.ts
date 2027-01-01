/**
 * The one menu (`bar-menu`) of `TopBar` in a narrow pane: what the bar shows side by side
 * where there is room, for boards, wikis, courses and diaries.
 */
import InfoIcon from '@lucide/svelte/icons/info';
import KeyboardIcon from '@lucide/svelte/icons/keyboard';
import Redo2Icon from '@lucide/svelte/icons/redo-2';
import Share2Icon from '@lucide/svelte/icons/share-2';
import Trash2Icon from '@lucide/svelte/icons/trash-2';
import Undo2Icon from '@lucide/svelte/icons/undo-2';

import type { MenuAction } from '$lib/components/menu/actions.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import type { ContainerBarTools } from './container-bar-tools.svelte.ts';

/** Folds registered container-bar tools into `TopBar`'s narrow-pane `bar-menu`. */
export function narrowContainerActions(tools: ContainerBarTools | undefined): MenuAction[] {
  if (!tools) return [];
  const list: MenuAction[] = [];
  if (tools.share) {
    const { label, onOpen } = tools.share;
    list.push({ id: 'share', label, icon: Share2Icon, separated: true, afterClose: onOpen });
  }
  if (tools.trash) {
    const { narrowId, label, onOpen } = tools.trash;
    list.push({ id: narrowId, label, icon: Trash2Icon, separated: true, afterClose: onOpen });
  }
  if (tools.menu && tools.menu.actions.length > 0) {
    tools.menu.actions.forEach((action, index) => {
      list.push(index === 0 ? { ...action, separated: true } : action);
    });
  }
  return list;
}

/** Builds the complete narrow-pane `bar-menu` action list for `TopBar`. */
export function buildTopBarNarrowActions(options: {
  workspace: Workspace;
  starLine: MenuAction | undefined;
  descriptionLabel: string | undefined;
  onDescribe: () => void;
  canShareBoard: boolean;
  onShareBoard: () => void;
  canRestoreCards: boolean;
  onOpenCardTrash: () => void;
  containerTools: ContainerBarTools | undefined;
  onOpenShortcuts?: (() => void) | undefined;
}): MenuAction[] {
  const {
    workspace,
    starLine,
    descriptionLabel,
    onDescribe,
    canShareBoard,
    onShareBoard,
    canRestoreCards,
    onOpenCardTrash,
    containerTools,
    onOpenShortcuts,
  } = options;
  const list: MenuAction[] = [
    {
      id: 'undo',
      label: m['UndoRedoHotKeys.canUndo'](),
      icon: Undo2Icon,
      disabled: !workspace.canUndo,
      run: () => void workspace.undoLast(),
    },
    {
      id: 'redo',
      label: m['UndoRedoHotKeys.canRedo'](),
      icon: Redo2Icon,
      disabled: !workspace.canRedo,
      run: () => void workspace.redoLast(),
    },
  ];
  if (starLine) list.push({ ...starLine, separated: true });
  if (descriptionLabel !== undefined) {
    list.push({
      id: 'description',
      label: descriptionLabel,
      icon: InfoIcon,
      separated: true,
      run: onDescribe,
    });
  }
  if (canShareBoard) {
    list.push({
      id: 'share',
      label: m.shell_share(),
      icon: Share2Icon,
      separated: true,
      afterClose: onShareBoard,
    });
  }
  if (canRestoreCards) {
    list.push({
      id: 'card-trash',
      label: m.shell_trash_cards(),
      icon: Trash2Icon,
      separated: true,
      run: onOpenCardTrash,
    });
  }
  list.push(...narrowContainerActions(containerTools));
  if (onOpenShortcuts) {
    list.push({
      id: 'shortcuts',
      label: m.shell_shortcuts(),
      icon: KeyboardIcon,
      separated: true,
      afterClose: onOpenShortcuts,
    });
  }
  return list;
}
