/**
 * The lines of the header's lists of choices: what the cards of a view are
 * grouped by, placed by, and depend on. Choosing a line that changes the view
 * writes it, one step of undo.
 */
import type { MenuAction } from '$lib/components/menu/actions.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { BoardView, PropertyTemplate } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

import {
  groupableProperties,
  groupingFields,
  groupProperty,
  type DisplayByChoice,
} from './view-fields.ts';

/** "Group by": the properties that can group, after "None" where a view may go ungrouped (`optional`). */
export function groupActions(board: BoardStore, view: BoardView, optional: boolean): MenuAction[] {
  const templates = board.board?.cardProperties ?? [];
  const groupedBy = groupProperty(view, templates);
  const groupBy = (template: PropertyTemplate | undefined): void => {
    if ((template?.id ?? '') === (view.fields.groupBy ?? '')) return;
    // One change, so that one undo brings back the grouping and its columns.
    void board.setViewFields(view.id, groupingFields(template), 'groupBy');
  };
  const none: MenuAction = {
    id: 'none',
    label: m['GroupBy.ungroup'](),
    checked: groupedBy === undefined,
    run: () => {
      groupBy(undefined);
    },
  };
  return [
    ...(optional ? [none] : []),
    ...groupableProperties(templates).map((template, at) => ({
      id: template.id,
      label: template.name,
      checked: template.id === groupedBy?.id,
      separated: optional && at === 0,
      run: () => {
        groupBy(template);
      },
    })),
  ];
}

/** "Display by" and "Dependencies": the lines of `choices`, which `member` of the view keeps. */
export function choiceActions(
  board: BoardStore,
  view: BoardView,
  choices: readonly DisplayByChoice[],
  member: 'dateProperty' | 'dependencyPropertyId',
): MenuAction[] {
  return choices.map(({ write, ...line }) => ({
    ...line,
    // The line of "none" has the empty identifier, which names nothing in the markup.
    id: line.id || '(none)',
    run: () => {
      if (write) void board.setViewFields(view.id, { [member]: line.id }, member);
    },
  }));
}
