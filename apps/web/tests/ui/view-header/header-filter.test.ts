/**
 * The filter and the sort of a view, from the tools of its header: conditions
 * and groups of them, saved as they are typed, and the lines of a sort. The
 * header itself is in `header.test.ts`.
 */
import { cleanup, fireEvent, screen, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it } from 'vitest';

import type { FilterGroup } from '$lib/logic/wire.ts';

import { STATUS } from '../../state/support.ts';

import {
  mount,
  one,
  toolButton,
  openMenu,
  all,
  lineTexts,
  menuLine,
  choose,
  settled,
  press,
  pick,
} from './header.support.ts';

afterEach(() => {
  cleanup();
});

describe('the filter', () => {
  const nested: FilterGroup = {
    operation: 'or',
    filters: [
      { propertyId: STATUS, condition: 'includes', values: ['todo'] },
      { propertyId: 'title', condition: 'contains', values: ['mm'] },
    ],
  };
  /** A group in the filter with one deeper than the editor goes in it, as another client can write it. */
  const wrapper: FilterGroup = { operation: 'and', filters: [nested] };
  /** What a condition begins with. */
  const condition = { propertyId: STATUS, condition: 'includes' as const, values: [] };
  const and = (...filters: FilterGroup['filters']): FilterGroup => ({ operation: 'and', filters });

  async function openFilter(): Promise<HTMLElement> {
    await fireEvent.click(toolButton('filter'));
    return screen.findByTestId('filter-editor');
  }
  const rows = (editor: HTMLElement): HTMLElement[] => all('[data-filter-row]', editor);
  const add = (editor: HTMLElement): Promise<void> =>
    press(one(editor, '[data-tool="add-filter"]'));
  const slot = (row: HTMLElement | undefined, name: string): HTMLElement =>
    one(row, `[data-slot="${name}"]`);

  it('gets a condition, changes its property and condition, and saves typed text on Enter', async () => {
    const { view, fields, board } = await mount('List');
    const editor = await openFilter();
    expect(editor).toHaveTextContent('No conditions');
    await add(editor);
    expect(fields().filter.filters).toEqual([condition]);
    expect(toolButton('filter')).toHaveAccessibleName('Filter (1)');

    await openMenu(slot(rows(editor)[0], 'filter-property'));
    // What cannot be filtered by is not offered; the title is.
    await menuLine('Title');
    expect(lineTexts()).toEqual(['Title', 'Status', 'Owner', 'Note']);
    await choose('Title');
    await settled();
    const title = { propertyId: 'title', condition: 'is', values: [] };
    expect(fields().filter.filters).toEqual([title]);

    await pick(slot(rows(editor)[0], 'filter-condition'), 'contains');
    const text = within(editor).getByLabelText('Value for Title');
    await fireEvent.input(text, { target: { value: 'mm' } });
    // Typing alone saves nothing.
    await settled();
    expect(fields().filter.filters).toEqual([{ ...title, condition: 'contains' }]);
    await fireEvent.keyDown(text, { key: 'Enter' });
    await settled();
    expect(fields().filter.filters).toEqual([{ ...title, condition: 'contains', values: ['mm'] }]);
    expect(board.cardsOf(view()).map((card) => card.title)).toEqual(['Gamma']);
  });

  it('saves text that was typed and not confirmed when the field goes away', async () => {
    const { view, fields, board, unmount } = await mount('List');
    const startsWith = { propertyId: 'note', condition: 'startsWith' as const };
    await board.setViewFields(view().id, { filter: and({ ...startsWith, values: ['a'] }) });
    const text = within(await openFilter()).getByLabelText('Value for Note');
    expect(text).toHaveValue('a');
    await fireEvent.input(text, { target: { value: 'ab' } });
    unmount();
    await settled();
    expect(fields().filter.filters).toEqual([{ ...startsWith, values: ['ab'] }]);
  });

  it('follows a change somebody else made while the editor is open', async () => {
    const { view, board } = await mount('List');
    const editor = await openFilter();
    await add(editor);
    await board.setViewFields(view().id, {
      filter: and({ propertyId: 'note', condition: 'endsWith', values: ['z'] }),
    });
    await tick();
    expect(slot(rows(editor)[0], 'filter-property')).toHaveTextContent('Note');
    expect(slot(rows(editor)[0], 'filter-condition')).toHaveTextContent('ends with');
    expect(within(editor).getByLabelText('Value for Note')).toHaveValue('z');
  });

  it('keeps a group deeper than it goes through adding, changing and removing', async () => {
    const { view, fields, board, workspace } = await mount('List');
    await board.setViewFields(view().id, { filter: and(wrapper) });
    workspace.undo.clear();
    const stored = fields().filter.filters[0];
    expect(toolButton('filter')).toHaveAccessibleName('Filter (2)');

    const editor = await openFilter();
    expect(within(editor).getByTestId('filter-nested')).toHaveTextContent(
      'Nested groups of conditions: 1.',
    );
    expect(rows(editor)).toHaveLength(0);

    await add(editor);
    // The group's conditions are not the filter's: the first free property is still the first one.
    expect(fields().filter).toEqual(and(wrapper, condition));
    expect(fields().filter.filters[0]).toEqual(stored);

    // With two parts there is a choice between all and any.
    // The first "Any condition" is the filter's own; the group's comes after it.
    const [any] = within(editor).getAllByText('Any condition');
    if (!any) throw new Error('no "Any condition"');
    await press(any);
    expect(fields().filter).toEqual({ operation: 'or', filters: [wrapper, condition] });

    await pick(slot(rows(editor)[0], 'filter-condition'), 'is empty');
    expect(fields().filter.filters[0]).toEqual(wrapper);
    expect(rows(editor)[0]?.querySelector('[data-slot="property-select"]')).toBeNull();

    await press(one(rows(editor)[0], '[data-remove]'));
    expect(fields().filter).toEqual({ operation: 'or', filters: [wrapper] });
    // The focus is not left on the button that went away with its line.
    expect(one(editor, '[data-tool="add-filter"]')).toHaveFocus();

    // Undo, step by step, back to the filter as it was, the group whole at every step.
    for (let step = 0; step < 4; step += 1) {
      await workspace.undoLast();
      expect(fields().filter.filters[0]).toEqual(wrapper);
    }
    expect(fields().filter).toEqual(and(wrapper));
    expect(workspace.canUndo).toBe(false);
  });

  it('makes a group, asks all of it, adds to it, takes it apart and deletes one', async () => {
    const { fields } = await mount('List');
    const editor = await openFilter();
    await add(editor);
    const addGroup = one(editor, '[data-tool="add-group"]');
    await press(addGroup);
    // The group asks the other of what the filter asks, with one condition to begin with.
    expect(fields().filter).toEqual(and(condition, { operation: 'or', filters: [condition] }));
    // The one group there is: second at first, last after the filter has more parts.
    const box = (): HTMLElement => one(editor, '[data-filter-group]');
    expect(rows(box())).toHaveLength(1);
    expect(rows(editor)).toHaveLength(2);
    // One condition: nothing to choose between yet.
    expect(box().querySelector('[role="radiogroup"]')).toBeNull();

    await press(slot(box(), 'add-to-group'));
    expect(rows(box())).toHaveLength(2);
    const group = (): FilterGroup => fields().filter.filters[1] as FilterGroup;
    expect(group().filters).toHaveLength(2);
    expect(group().filters[1]).not.toEqual(condition);
    await press(within(box()).getByText('All conditions'));
    expect(group().operation).toBe('and');
    expect(fields().filter.operation).toBe('and');

    // A condition of the group is changed where it is.
    await pick(slot(rows(box())[0], 'filter-condition'), 'is empty');
    expect(group().filters[0]).toEqual({ ...condition, condition: 'isEmpty' });
    expect(fields().filter.filters[0]).toEqual(condition);

    const withoutGroup = (): void => {
      expect(fields().filter.filters).toHaveLength(3);
      expect(editor.querySelector('[data-filter-group]')).toBeNull();
    };
    await pick(slot(box(), 'group-menu'), 'Ungroup');
    withoutGroup();
    expect(one(editor, '[data-tool="add-filter"]')).toHaveFocus();

    await press(addGroup);
    await pick(slot(box(), 'group-menu'), 'Delete the group');
    withoutGroup();

    // The group goes with its last condition.
    await press(addGroup);
    expect(fields().filter.filters).toHaveLength(4);
    await press(one(rows(box())[0], '[data-remove]'));
    withoutGroup();
  });
});

describe('the sort', () => {
  it('adds, reverses, moves and removes lines, and says what a sort turns off', async () => {
    const { fields } = await mount('List');
    await fireEvent.click(toolButton('sort'));
    const editor = await screen.findByTestId('sort-editor');
    const labelled = (name: string): HTMLElement => within(editor).getByLabelText(name);
    expect(editor).toHaveTextContent('No sort');
    expect(within(editor).queryByTestId('sort-notice')).toBeNull();

    const add = one(editor, '[data-tool="add-sort"]');
    // A property is sorted by once.
    for (const [offered, name] of [
      [['Title', 'Status', 'Owner', 'Note'], 'Status'],
      [['Title', 'Owner', 'Note'], 'Title'],
    ] as const) {
      await openMenu(add);
      await menuLine('Title');
      expect(lineTexts()).toEqual(offered);
      await choose(name);
      await settled();
    }
    const byStatus = { propertyId: STATUS, reversed: false };
    expect(fields().sort).toEqual([byStatus, { propertyId: '__title', reversed: false }]);
    expect(within(editor).getByTestId('sort-notice')).toHaveTextContent('cannot be dragged');
    expect(toolButton('sort')).toHaveAccessibleName('Sort (2)');

    await press(labelled('Title: Ascending. Press to reverse.'));
    expect(fields().sort[1]).toEqual({ propertyId: '__title', reversed: true });
    expect(labelled('Title: Descending. Press to reverse.')).toHaveTextContent('Descending');

    expect(labelled('Move Status up')).toBeDisabled();
    expect(labelled('Move Title down')).toBeDisabled();
    await press(labelled('Move Title up'));
    expect(fields().sort.map((option) => option.propertyId)).toEqual(['__title', STATUS]);
    expect(one(editor, '[role="status"]')).toHaveTextContent('Title is now number 1 of 2.');
    // The button that was pressed is off now; the focus is on the line's other one.
    expect(labelled('Move Title down')).toHaveFocus();

    await press(labelled('Remove the sort by Title'));
    expect(fields().sort).toEqual([byStatus]);
    expect(add).toHaveFocus();
  });
});
