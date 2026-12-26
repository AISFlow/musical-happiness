/**
 * A rule as one sentence of the reader's language, said of the draft while it
 * is built: "When “Status” changes to “Done”, set “Completed” to today." What
 * is not chosen yet, or is gone from the board, is said to be so rather than
 * left blank or shown as an identifier. Each language's messages join the
 * parts their own way: in Korean no particle follows a name, which would have
 * to change with it, and a condition is said of the card ("… 카드일 때만").
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { PropertyTemplate } from '$lib/logic/wire.ts';
import type {
  AutomationAction,
  AutomationCondition,
  AutomationSettings,
  AutomationTrigger,
  AutomationValue,
} from '$lib/state/board-automation-types.ts';

import { fits } from './rule-draft.ts';

/** The parts of a rule that say what it does. */
export type RuleParts = Pick<AutomationSettings, 'trigger' | 'conditions' | 'actions'>;

/** What names the parts of a rule: the board's properties, its people, and the reader's language. */
export interface SummaryContext {
  properties: readonly PropertyTemplate[];
  personName: (userId: string) => string;
  locale: string;
}

/** How much of a text that somebody wrote (a comment, a value) the sentence shows, in characters. */
const TEXT_SHOWN = 80;
/** The most people named one by one; past one more, the rest are counted. */
const PEOPLE_NAMED = 3;

let graphemes: Intl.Segmenter | undefined;

/** A text on one line, cut with "…" and never inside a character. */
function short(text: string): string {
  const line = text.replace(/\s+/g, ' ').trim();
  if (line.length <= TEXT_SHOWN) return line;
  graphemes ??= new Intl.Segmenter(undefined, { granularity: 'grapheme' });
  const characters = Array.from(graphemes.segment(line), (part) => part.segment);
  if (characters.length <= TEXT_SHOWN) return line;
  return `${characters.slice(0, TEXT_SHOWN).join('').trimEnd()}…`;
}

/** The words of a rule's parts on one board. */
class Words {
  readonly #context: SummaryContext;

  constructor(context: SummaryContext) {
    this.#context = context;
  }

  #find(id: string): PropertyTemplate | undefined {
    return this.#context.properties.find((property) => property.id === id);
  }

  typeOf(id: string): PropertyTemplate['type'] | undefined {
    return this.#find(id)?.type;
  }

  property(id: string): string {
    return id === '' ? m.automations_unset() : (this.#find(id)?.name ?? m.automations_gone());
  }

  person(userId: string): string {
    return userId === '' ? m.automations_unset() : this.#context.personName(userId);
  }

  /** The label of the option `optionId` of the property `id`. */
  option(id: string, optionId: string): string {
    if (id === '' || optionId === '') return m.automations_unset();
    const options = this.#find(id)?.options ?? [];
    return options.find((one) => one.id === optionId)?.label ?? m.automations_gone();
  }

  /**
   * A value of the property `id`: its option's label, checked or not, or the
   * text itself. Of a property that is gone, or is now of a kind with no such
   * value, nobody can tell a text from an option's identifier: neither is shown.
   */
  value(id: string, value: string): string {
    if (id === '' || value.trim() === '') return m.automations_unset();
    const property = this.#find(id);
    if (!property || !fits.compared(property)) return m.automations_gone();
    switch (property.type) {
      case 'select':
      case 'multiSelect':
        return this.option(id, value);
      case 'checkbox':
        return value === 'true' ? m.automation_checked() : m.automation_unchecked();
      default:
        return short(value);
    }
  }

  days(count: number): string {
    const { locale } = this.#context;
    const format = { style: 'unit', unit: 'day', unitDisplay: 'long' } as const;
    return new Intl.NumberFormat(locale, format).format(count);
  }

  /** Those a rule tells, the first few by name. */
  told(userIds: readonly string[], assignees: boolean): string {
    const fold = userIds.length > PEOPLE_NAMED + 1;
    const named = fold ? userIds.slice(0, PEOPLE_NAMED) : userIds;
    const people = named.map((id) => this.person(id));
    if (fold) people.push(m.automations_others({ count: String(userIds.length - named.length) }));
    if (assignees) people.push(m.automations_the_assignees());
    if (people.length === 0) return m.automations_unset();
    return new Intl.ListFormat(this.#context.locale, { type: 'conjunction' }).format(people);
  }
}

function triggerClause(trigger: AutomationTrigger, words: Words): string {
  switch (trigger.type) {
    case 'cardCreated':
      return trigger.from === 'form' ? m.automations_when_form() : m.automations_when_created();
    case 'propertyChanged': {
      const property = words.property(trigger.propertyId);
      if (!trigger.to) return m.automations_when_changed({ property });
      const value = words.value(trigger.propertyId, trigger.to);
      // Of a property of several options, the server fires once this one is newly among them.
      return words.typeOf(trigger.propertyId) === 'multiSelect'
        ? m.automations_when_added({ property, value })
        : m.automations_when_changed_to({ property, value });
    }
    case 'assigned':
      return trigger.propertyId
        ? m.automations_when_assigned_in({ property: words.property(trigger.propertyId) })
        : m.automations_when_assigned();
    case 'unassigned':
      return trigger.propertyId
        ? m.automations_when_unassigned_in({ property: words.property(trigger.propertyId) })
        : m.automations_when_unassigned();
    case 'dueReached':
      return m.automations_when_due();
    case 'commentAdded':
      return m.automations_when_commented();
  }
}

function conditionClause(condition: AutomationCondition, words: Words): string {
  switch (condition.type) {
    case 'propertyEquals': {
      const property = words.property(condition.propertyId);
      const value = words.value(condition.propertyId, condition.value);
      // Of a property of several options, the server asks whether it is among them.
      return words.typeOf(condition.propertyId) === 'multiSelect'
        ? m.automations_if_has({ property, value })
        : m.automations_if_equals({ property, value });
    }
    case 'propertyEmpty':
      return m.automations_if_empty({ property: words.property(condition.propertyId) });
    case 'propertyNotEmpty':
      return m.automations_if_not_empty({ property: words.property(condition.propertyId) });
    case 'assigneeIncludes': {
      const person = words.person(condition.userId);
      return condition.propertyId
        ? m.automations_if_assignee_in({ property: words.property(condition.propertyId), person })
        : m.automations_if_assignee({ person });
    }
    case 'isTopLevel':
      return m.automations_if_top();
    case 'isChild':
      return m.automations_if_child();
  }
}

function setClause(propertyId: string, value: AutomationValue, words: Words): string {
  const property = words.property(propertyId);
  switch (value.kind) {
    case 'now':
      return m.automations_do_now({ property });
    case 'today': {
      const days = value.days ?? 0;
      if (!Number.isInteger(days)) {
        return m.automations_do_set({ property, value: m.automations_unset() });
      }
      if (days === 0) return m.automations_do_today({ property });
      const away = words.days(Math.abs(days));
      return days > 0
        ? m.automations_do_after({ property, days: away })
        : m.automations_do_before({ property, days: away });
    }
    case 'option': {
      const label = words.option(propertyId, value.optionId);
      // The server adds an option to those a property of several holds already.
      return words.typeOf(propertyId) === 'multiSelect'
        ? m.automations_do_add({ property, value: label })
        : m.automations_do_set({ property, value: label });
    }
    case 'text':
      if (words.typeOf(propertyId) === 'checkbox') {
        return value.text === 'true'
          ? m.automations_do_check({ property })
          : m.automations_do_uncheck({ property });
      }
      return value.text === ''
        ? m.automations_do_clear({ property })
        : m.automations_do_set({ property, value: words.value(propertyId, value.text) });
  }
}

function actionClause(action: AutomationAction, words: Words): string {
  switch (action.type) {
    case 'moveToColumn':
      return m.automations_do_move({
        property: words.property(action.propertyId),
        value: words.option(action.propertyId, action.optionId),
      });
    case 'setProperty':
      return setClause(action.propertyId, action.value, words);
    case 'clearProperty':
      return m.automations_do_clear({ property: words.property(action.propertyId) });
    case 'addAssignee': {
      const named = {
        property: words.property(action.propertyId),
        person: words.person(action.userId),
      };
      // A property of one person changes hands; one of several gains the person.
      return words.typeOf(action.propertyId) === 'multiPerson'
        ? m.automations_do_assign_also(named)
        : m.automations_do_assign(named);
    }
    case 'removeAssignee':
      return m.automations_do_unassign({
        property: words.property(action.propertyId),
        person: words.person(action.userId),
      });
    case 'addComment':
      return m.automations_do_comment({ text: short(action.text) || m.automations_unset() });
    case 'notifyUsers':
      return m.automations_do_notify({
        people: words.told(action.userIds ?? [], action.assignees === true),
      });
  }
}

/** What the rule does, as a sentence: when, for which cards, and what in which order. */
export function ruleSentence(rule: RuleParts, context: SummaryContext): string {
  const words = new Words(context);
  const when = triggerClause(rule.trigger, words);
  const then = rule.actions
    .map((action) => actionClause(action, words))
    .reduce((before, action) => m.automations_summary_then({ before, action }));
  if (rule.conditions.length === 0) return m.automations_summary({ when, then });
  const conditions = rule.conditions
    .map((condition) => conditionClause(condition, words))
    .reduce((before, condition) => m.automations_summary_and({ before, condition }));
  return m.automations_summary_if({ when, conditions, then });
}
