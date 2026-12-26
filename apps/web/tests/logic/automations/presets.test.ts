/**
 * The templates of a new rule (`presets.ts`): made of the board's own
 * properties, each a rule the server would take as it stands, doing with less
 * where the board has less, and off with a reason where it could do nothing.
 */
import { describe, expect, it } from 'vitest';

import { presetsFor, type PresetBoard, type PresetId } from '$lib/features/automations/presets.ts';
import { fits, NAME_MAX, newRule, ruleReady } from '$lib/features/automations/rule-draft.ts';
import { dueDateOf } from '$lib/logic/board-insights-completion.ts';
import type { PropertyTemplate, PropertyType } from '$lib/logic/wire.ts';

const property = (
  id: string,
  type: PropertyType,
  name = id,
  options: string[] = [],
): PropertyTemplate => ({
  id,
  name,
  type,
  options: options.map((label) => ({ id: label.toLowerCase(), label, color: 'blue' })),
});

const STATUS = property('status', 'select', 'Status', ['Todo', 'Doing', 'Done']);
const OWNER = property('owner', 'person', 'Owner');
const DUE = property('due', 'date', 'Due');
const COMPLETED = property('completed', 'date', 'Completed on');
const PAID = property('paid', 'checkbox', 'Paid');
const FINISHED = property('finished', 'checkbox', 'Finished');

const board = (properties: PropertyTemplate[], change: Partial<PresetBoard> = {}): PresetBoard => ({
  properties,
  doneWhen: undefined,
  dueDatePropertyId: 'due',
  userId: 'me',
  ...change,
});

/** The templates of done cards for a board: one for each rule they would make. */
const doneRules = (of: PresetBoard) =>
  presetsFor(of).flatMap((one) => (one.id === 'done' && one.rule ? [one.rule] : []));

/**
 * A card as `rules` leave it once `change` is written to it, as the server runs
 * them (`board_automations/decide.rs`): what fires a rule and its conditions
 * are asked of the card as the write left it, and a condition that does not
 * hold keeps back every action of its rule.
 */
function written(
  rules: ReturnType<typeof doneRules>,
  before: Record<string, string>,
  change: Record<string, string>,
  today: string,
): Record<string, string> {
  const after = { ...before, ...change };
  const card = { ...after };
  for (const { trigger, conditions, actions } of rules) {
    if (trigger.type !== 'propertyChanged') throw new Error(trigger.type);
    const { propertyId, to } = trigger;
    if (after[propertyId] !== to || before[propertyId] === to) continue;
    const holds = conditions.every((condition) => {
      if (condition.type !== 'propertyEmpty') throw new Error(condition.type);
      return (after[condition.propertyId] ?? '') === '';
    });
    if (!holds) continue;
    for (const action of actions) {
      if (action.type !== 'setProperty') throw new Error(action.type);
      const { value } = action;
      card[action.propertyId] = value.kind === 'text' ? value.text : today;
    }
  }
  return card;
}

/** The template `id` for a board. */
function preset(id: PresetId, of: PresetBoard) {
  const found = presetsFor(of).find((one) => one.id === id);
  if (!found) throw new Error(`no template ${id}`);
  return found;
}

describe('a card moved to done', () => {
  it('is dated, and its box ticked, by whichever the board has', () => {
    const both = preset('done', board([STATUS, DUE, COMPLETED, FINISHED])).rule;
    expect(both?.trigger).toEqual({ type: 'propertyChanged', propertyId: 'status', to: 'done' });
    expect(both?.actions).toEqual([
      { type: 'setProperty', propertyId: 'finished', value: { kind: 'text', text: 'true' } },
      { type: 'setProperty', propertyId: 'completed', value: { kind: 'today', days: 0 } },
    ]);
    expect(preset('done', board([STATUS, DUE, COMPLETED])).rule?.actions).toHaveLength(1);
  });

  it('never has its due date or a box of another meaning written over', () => {
    const off = preset('done', board([STATUS, DUE, PAID]));
    expect(off.rule).toBeUndefined();
    expect(off.needs).toContain('Completed on');
  });

  it('never has the date the board falls back to for its due date written over', () => {
    // A board that names no due date is due by its first date, whatever that one is called.
    for (const dueDatePropertyId of [undefined, null, 'deleted', 'status', 'completed']) {
      const off = preset('done', board([STATUS, COMPLETED], { dueDatePropertyId }));
      expect(off.rule, String(dueDatePropertyId)).toBeUndefined();
      expect(off.needs).toBe(
        '“Completed on” is the due date of this board, which is left alone. ' +
          'Choose another date property as the due date first.',
      );
    }
    const automatic = (properties: PropertyTemplate[]) =>
      preset('done', board(properties, { dueDatePropertyId: undefined })).rule?.actions;
    expect(automatic([STATUS, COMPLETED, DUE])).toBeUndefined();
    expect(automatic([STATUS, DUE, COMPLETED])).toMatchObject([{ propertyId: 'completed' }]);
    // The box is still ticked, the date beside it left alone.
    expect(automatic([STATUS, COMPLETED, FINISHED])).toMatchObject([{ propertyId: 'finished' }]);
  });

  it('never has a planned end written over', () => {
    for (const name of [
      ...['종료일', '계약 종료일', 'End date', '시작일', 'Start date'],
      ...['Completion deadline', 'Estimated completion', 'Completion estimate'],
      ...['Scheduled completion', '완료 예상일', '완료 희망일'],
    ]) {
      const planned = board([STATUS, DUE, property('plan', 'date', name)]);
      expect(preset('done', planned).rule, name).toBeUndefined();
    }
  });

  it('has a template for each option that means done, which names it', () => {
    const stage = property('stage', 'select', 'Stage', ['Doing', 'Done', 'Shipped']);
    const of = (properties: PropertyTemplate[], optionIds: string[]) =>
      presetsFor(
        board(properties, { doneWhen: { kind: 'option', propertyId: 'stage', optionIds } }),
      ).filter((one) => one.id === 'done');
    const both = of([stage, DUE, COMPLETED], ['shipped', 'done', 'deleted']);
    expect(both.map((one) => one.title)).toEqual([
      'Mark finished cards as completed: “Done”',
      'Mark finished cards as completed: “Shipped”',
    ]);
    expect(both.map((one) => one.rule?.name)).toEqual(both.map((one) => one.title));
    expect(both.map((one) => one.rule?.trigger)).toEqual([
      { type: 'propertyChanged', propertyId: 'stage', to: 'done' },
      { type: 'propertyChanged', propertyId: 'stage', to: 'shipped' },
    ]);
    // Going on from "Done" to "Shipped" keeps the day the card was first done.
    for (const { rule } of both) {
      expect(rule?.conditions).toEqual([{ type: 'propertyEmpty', propertyId: 'completed' }]);
    }
    const [alone, ...none] = of([stage, DUE, COMPLETED], ['shipped']);
    expect(none).toEqual([]);
    expect(alone?.title).toBe('Mark finished cards as completed');
    expect(alone?.rule).toMatchObject({ trigger: { to: 'shipped' }, conditions: [] });
    // Without a rule, the status tells as many.
    expect(
      presetsFor(board([stage, DUE, COMPLETED])).flatMap((one) =>
        one.id === 'done' ? [one.option] : [],
      ),
    ).toEqual(['done', 'shipped']);
  });

  describe('on a board of several done options, with both a date and a box', () => {
    const STAGE = property('stage', 'select', 'Stage', ['Doing', 'Done', 'Shipped']);
    const both = board([STAGE, DUE, COMPLETED, FINISHED]);

    it('is ticked by one rule and dated by another, for each option', () => {
      const done = presetsFor(both).filter((one) => one.id === 'done');
      expect(done.map(({ title, option, part }) => [title, option, part])).toEqual([
        ['Check off finished cards: “Done”', 'done', 'box'],
        ['Record when cards were finished: “Done”', 'done', 'date'],
        ['Check off finished cards: “Shipped”', 'shipped', 'box'],
        ['Record when cards were finished: “Shipped”', 'shipped', 'date'],
      ]);
      for (const { rule, part } of done) {
        expect(rule?.conditions).toEqual(
          part === 'date' ? [{ type: 'propertyEmpty', propertyId: 'completed' }] : [],
        );
        expect(rule?.actions).toMatchObject([
          { propertyId: part === 'date' ? 'completed' : 'finished' },
        ]);
      }
    });

    it('keeps the first day going on from “Done” to “Shipped”', () => {
      const rules = doneRules(both);
      const first = written(rules, { stage: 'doing' }, { stage: 'done' }, '2026-12-01');
      expect(first).toEqual({ stage: 'done', finished: 'true', completed: '2026-12-01' });
      expect(written(rules, first, { stage: 'shipped' }, '2026-12-05')).toEqual({
        stage: 'shipped',
        finished: 'true',
        completed: '2026-12-01',
      });
    });

    it('is ticked again when it was opened again, dated as it is', () => {
      const reopened = { stage: 'doing', finished: 'false', completed: '2026-12-01' };
      for (const stage of ['done', 'shipped']) {
        expect(written(doneRules(both), reopened, { stage }, '2026-12-09')).toEqual({
          stage,
          finished: 'true',
          completed: '2026-12-01',
        });
      }
    });

    it('is still one rule for each option where only one of them can be written', () => {
      const titles = (properties: PropertyTemplate[]) =>
        doneRules(board(properties)).map((rule) => [rule.name, rule.conditions.length]);
      expect(titles([STAGE, DUE, FINISHED])).toEqual([
        ['Mark finished cards as completed: “Done”', 0],
        ['Mark finished cards as completed: “Shipped”', 0],
      ]);
      expect(titles([STAGE, DUE, COMPLETED])).toEqual([
        ['Mark finished cards as completed: “Done”', 1],
        ['Mark finished cards as completed: “Shipped”', 1],
      ]);
    });
  });

  it('is never told by a select of another meaning, whatever its colours', () => {
    const priority: PropertyTemplate = {
      ...property('priority', 'select', 'Priority', ['High', 'Medium']),
      options: [
        { id: 'high', label: 'High', color: 'red' },
        { id: 'medium', label: 'Medium', color: 'yellow' },
        { id: 'low', label: 'Low', color: 'green' },
      ],
    };
    const plain = board([priority, OWNER, DUE, COMPLETED]);
    expect(preset('done', plain).needs).toBe(
      'Needs a status with an option for done, or a checkbox for it.',
    );
    expect(preset('start', plain).needs).toContain('a status property');
    expect(preset('sort', plain).needs).toContain('a status property');
    // The board's own rule makes columns of any select.
    const ruled = board([priority, OWNER, DUE, COMPLETED], {
      doneWhen: { kind: 'option', propertyId: 'priority', optionIds: ['low'] },
    });
    expect(preset('done', ruled).rule?.trigger).toMatchObject({
      propertyId: 'priority',
      to: 'low',
    });
    expect(preset('start', ruled).rule?.actions).toMatchObject([{ optionId: 'medium' }]);
  });

  it('is known by the board’s rule before its status', () => {
    const stage = property('stage', 'select', 'Phase', ['Draft', 'Live']);
    const byOption = board([STATUS, stage, DUE, COMPLETED], {
      doneWhen: { kind: 'option', propertyId: 'stage', optionIds: ['gone', 'live'] },
    });
    expect(preset('done', byOption).rule?.trigger).toMatchObject({
      propertyId: 'stage',
      to: 'live',
    });
    // Of a property of several options as well.
    const tags = property('tags', 'multiSelect', 'Tags', ['A', 'Shipped']);
    const byTag = board([STATUS, tags, DUE, COMPLETED], {
      doneWhen: { kind: 'option', propertyId: 'tags', optionIds: ['shipped'] },
    });
    expect(preset('done', byTag).rule?.trigger).toMatchObject({
      propertyId: 'tags',
      to: 'shipped',
    });
    // A rule of a box: the status moved to done ticks it, whatever it is named.
    const byBox = board([STATUS, PAID], { doneWhen: { kind: 'checkbox', propertyId: 'paid' } });
    expect(preset('done', byBox).rule).toMatchObject({
      trigger: { propertyId: 'status', to: 'done' },
      actions: [{ propertyId: 'paid', value: { kind: 'text', text: 'true' } }],
    });
  });

  it('is told by a box alone on a board with no status', () => {
    const { rule } = preset('done', board([FINISHED, DUE, COMPLETED]));
    expect(rule?.trigger).toEqual({ type: 'propertyChanged', propertyId: 'finished', to: 'true' });
    expect(rule?.actions).toMatchObject([{ propertyId: 'completed' }]);
    expect(preset('done', board([COMPLETED])).needs).toContain('status');
  });
});

describe('a new card', () => {
  it('gets the first column and the admin only where it has none', () => {
    expect(preset('sort', board([STATUS])).rule).toMatchObject({
      trigger: { type: 'cardCreated' },
      conditions: [{ type: 'propertyEmpty', propertyId: 'status' }],
      actions: [{ type: 'moveToColumn', propertyId: 'status', optionId: 'todo' }],
    });
    expect(preset('own', board([OWNER])).rule).toMatchObject({
      conditions: [{ type: 'propertyEmpty', propertyId: 'owner' }],
      actions: [{ type: 'addAssignee', propertyId: 'owner', userId: 'me' }],
    });
  });

  it('is never put in a column that is done', () => {
    const backwards = property('status', 'select', 'Status', ['Done', 'Todo']);
    expect(preset('sort', board([backwards])).rule?.actions).toMatchObject([{ optionId: 'todo' }]);
    expect(
      preset('sort', board([property('s', 'select', 'Status', ['Done'])])).rule,
    ).toBeUndefined();
  });
});

describe('a card that is assigned or due', () => {
  it('moves from the first column to the next before done', () => {
    expect(preset('start', board([STATUS, OWNER])).rule).toMatchObject({
      trigger: { type: 'assigned' },
      conditions: [{ type: 'propertyEquals', propertyId: 'status', value: 'todo' }],
      actions: [{ type: 'moveToColumn', propertyId: 'status', optionId: 'doing' }],
    });
    const short = property('status', 'select', 'Status', ['Todo', 'Done']);
    expect(preset('start', board([short, OWNER])).rule).toBeUndefined();
  });

  it('tells its assignees, or the admin where the board assigns nobody', () => {
    expect(preset('due', board([DUE, OWNER])).rule?.actions).toEqual([
      { type: 'notifyUsers', userIds: [], assignees: true },
    ]);
    const alone = preset('due', board([DUE]));
    expect(alone.title).toBe('Tell me when a card is due');
    expect(alone.rule?.actions).toEqual([
      { type: 'notifyUsers', userIds: ['me'], assignees: false },
    ]);
    expect(preset('due', board([OWNER])).needs).toBe('Needs a date property.');
  });
});

describe('the templates of any board', () => {
  const ALL = [STATUS, OWNER, DUE, COMPLETED, PAID, FINISHED];
  /** Two options that mean done, of names as long as a board may give them. */
  const LONG = property('long', 'select', 'Status', [
    'Todo',
    `Done ${'x'.repeat(NAME_MAX)}`,
    'Shipped',
  ]);
  const boards = [
    ...ALL.map((_, at) => ALL.filter((_, other) => other !== at)),
    ...ALL.map((one) => [one]),
    ALL,
    [LONG, DUE, COMPLETED],
    [LONG, DUE, COMPLETED, FINISHED],
    [COMPLETED, STATUS, FINISHED],
    [property('formula', 'formula'), property('made', 'createdTime')],
    [],
  ].flatMap((properties) => [
    board(properties),
    board(properties, { userId: '' }),
    board(properties, { dueDatePropertyId: undefined }),
    board(properties, { doneWhen: { kind: 'checkbox', propertyId: 'finished' } }),
    board(properties, { doneWhen: { kind: 'option', propertyId: 'status', optionIds: ['done'] } }),
  ]);

  it('are rules that may be sent as they stand, of properties the server takes there', () => {
    for (const of of boards) {
      const find = (id: string) => of.properties.find((one) => one.id === id);
      const holds = (id: string, fit: (one: PropertyTemplate) => boolean): void => {
        const named = find(id);
        expect(named && fit(named), id).toBe(true);
      };
      for (const { rule, needs } of presetsFor(of)) {
        if (!rule) {
          expect(needs).not.toBe('');
          continue;
        }
        expect(ruleReady({ ...newRule('UTC'), ...rule })).toBe(true);
        expect(rule.name.length).toBeLessThanOrEqual(NAME_MAX);
        if ('propertyId' in rule.trigger && rule.trigger.propertyId) {
          holds(rule.trigger.propertyId, fits.any);
        }
        const due = dueDateOf(of.properties, of.dueDatePropertyId);
        for (const action of rule.actions) {
          if ('propertyId' in action) expect(action.propertyId).not.toBe(due?.id);
          if (action.type === 'setProperty') holds(action.propertyId, fits.set);
          if (action.type === 'moveToColumn') holds(action.propertyId, fits.column);
          if (action.type === 'addAssignee') holds(action.propertyId, fits.people);
        }
      }
    }
  });

  it('are told apart by their kind, their part and their option', () => {
    for (const of of boards) {
      const keys = presetsFor(of).map(({ id, part, option }) => [id, part, option].join(' '));
      expect(new Set(keys).size).toBe(keys.length);
    }
    // An option of a long name is left out of the rule's, which still says what it writes.
    expect(doneRules(board([LONG, DUE, COMPLETED, FINISHED])).map((rule) => rule.name)).toEqual([
      'Check off finished cards',
      'Record when cards were finished',
      'Check off finished cards: “Shipped”',
      'Record when cards were finished: “Shipped”',
    ]);
  });

  it('come with those that fit first, every one of them always there', () => {
    const ids = (of: PresetBoard) => presetsFor(of).map((one) => [one.id, Boolean(one.rule)]);
    expect(ids(board([DUE]))).toEqual([
      ['due', true],
      ['done', false],
      ['sort', false],
      ['own', false],
      ['start', false],
    ]);
    expect(ids(board(ALL)).every(([, on]) => on)).toBe(true);
  });
});

it('no part of a rule names what the server computes', () => {
  expect(fits.any(property('f', 'formula'))).toBe(false);
  expect(fits.any(property('r', 'rollup'))).toBe(false);
  expect(fits.any(STATUS)).toBe(true);
});
