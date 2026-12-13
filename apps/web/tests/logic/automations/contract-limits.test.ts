/**
 * The builder's limits and kinds are the server's, as its contract publishes them
 * (`contracts/openapi.json`, which `cargo xtask openapi` writes from the model's own
 * constants): a limit or a kind changed there fails here, not as a refusal of a rule
 * the builder offered.
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';

import { describe, expect, it } from 'vitest';

import { AUTOMATIONS } from '$lib/api/contract-bounds.ts';
import {
  ACTION_TYPES,
  ACTIONS_MAX,
  AUTOMATIONS_MAX,
  CONDITION_TYPES,
  CONDITIONS_MAX,
  DAYS_MAX,
  NAME_MAX,
  NOTIFY_MAX,
  TEXT_MAX,
  TRIGGER_TYPES,
} from '$lib/features/automations/rule-draft.ts';

/** As much of a JSON Schema as the limits need. */
interface Schema {
  properties?: Record<string, Schema>;
  oneOf?: Schema[];
  enum?: string[];
  maxLength?: number;
  maxItems?: number;
  minimum?: number;
  maximum?: number;
}

const CONTRACTS = path.resolve(import.meta.dirname, '../../../../../contracts');
const schemas = (
  JSON.parse(readFileSync(path.join(CONTRACTS, 'openapi.json'), 'utf8')) as {
    components: { schemas: Record<string, Schema> };
  }
).components.schemas;

/** The schema `name` of the contract. */
function schema(name: string): Schema {
  const found = schemas[name];
  if (!found) throw new Error(`the contract has no schema ${name}`);
  return found;
}

/** The member `name` of `of`. */
function member(of: Schema, name: string): Schema {
  const found = of.properties?.[name];
  if (!found) throw new Error(`no member ${name}`);
  return found;
}

/** The variant of the union `name` whose `tag` is `value`. */
function variant(name: string, tag: string, value: string): Schema {
  const found = schema(name).oneOf?.find((one) => member(one, tag).enum?.[0] === value);
  if (!found) throw new Error(`${name} has no ${tag} ${value}`);
  return found;
}

/** The tags of the variants of the union `name`. */
function tags(name: string, tag: string): string[] {
  return (schema(name).oneOf ?? []).map((one) => member(one, tag).enum?.[0] ?? '').sort();
}

describe('the builder of rules', () => {
  it('offers every kind of part the server takes, and no other', () => {
    expect([...TRIGGER_TYPES].sort()).toEqual(tags('AutomationTrigger', 'type'));
    expect([...CONDITION_TYPES].sort()).toEqual(tags('AutomationCondition', 'type'));
    expect([...ACTION_TYPES].sort()).toEqual(tags('AutomationAction', 'type'));
  });

  it('holds a rule to the server’s limits via generated contract-bounds', () => {
    expect(AUTOMATIONS_MAX).toBe(AUTOMATIONS.perBoard);
    expect(NAME_MAX).toBe(AUTOMATIONS.nameMaxChars);
    expect(CONDITIONS_MAX).toBe(AUTOMATIONS.conditionsMax);
    expect(ACTIONS_MAX).toBe(AUTOMATIONS.actionsMax);
    expect(TEXT_MAX).toBe(AUTOMATIONS.textMaxChars);
    expect(DAYS_MAX).toBe(AUTOMATIONS.daysMax);
    expect(NOTIFY_MAX).toBe(AUTOMATIONS.notifyMax);

    const settings = schema('AutomationSettings');
    expect(member(settings, 'name').maxLength).toBe(AUTOMATIONS.nameMaxChars);
    expect(member(settings, 'conditions').maxItems).toBe(AUTOMATIONS.conditionsMax);
    expect(member(settings, 'actions').maxItems).toBe(AUTOMATIONS.actionsMax);
    expect(member(variant('AutomationAction', 'type', 'notifyUsers'), 'userIds').maxItems).toBe(
      AUTOMATIONS.notifyMax,
    );
    const days = member(variant('AutomationValue', 'kind', 'today'), 'days');
    expect([days.minimum, days.maximum]).toEqual([-AUTOMATIONS.daysMax, AUTOMATIONS.daysMax]);
    // Every text a rule holds: what a trigger waits for, a value compared or set, a comment.
    expect([
      member(variant('AutomationTrigger', 'type', 'propertyChanged'), 'to').maxLength,
      member(variant('AutomationCondition', 'type', 'propertyEquals'), 'value').maxLength,
      member(variant('AutomationValue', 'kind', 'text'), 'text').maxLength,
      member(variant('AutomationAction', 'type', 'addComment'), 'text').maxLength,
    ]).toEqual([
      AUTOMATIONS.textMaxChars,
      AUTOMATIONS.textMaxChars,
      AUTOMATIONS.textMaxChars,
      AUTOMATIONS.textMaxChars,
    ]);
  });
});
