/**
 * A form's settings as the editor opens and saves them: less what names what
 * the board no longer has, so that saving is never refused for what the admin
 * did not change (`prunedSettings`); and the day a date set unasked starts on,
 * where the admin is (`localDay`). The server checks what is left
 * (`BoardFormSettings::check`).
 */
import { isAskedType } from '$lib/logic/intake-form.ts';
import { isEmailEntry, isNumberEntry, isUrlEntry } from '$lib/logic/property-entry.ts';
import type { PropertyTemplate } from '$lib/logic/wire.ts';
import type {
  BoardFormSettings,
  FormField,
  RandomAssignment,
} from '$lib/state/board-form-types.ts';

type Properties = ReadonlyMap<string, PropertyTemplate>;

/** Whether `value` is an option of a select, or a state of a checkbox. */
function isValueOf(property: PropertyTemplate | undefined, value: string): boolean {
  if (property?.type === 'checkbox') return value === 'true' || value === 'false';
  return property?.type === 'select' && property.options.some((option) => option.id === value);
}

/** What a text set unasked must be for a property of a kind that takes texts. */
const ENTRY: Partial<Record<PropertyTemplate['type'], (text: string) => boolean>> = {
  number: isNumberEntry,
  email: isEmailEntry,
  url: isUrlEntry,
};

/**
 * The value set unasked as it still fits `property`, as the server takes it
 * (a text of a property that became a number, say, no longer does);
 * `undefined` where it does not.
 */
function fitted(property: PropertyTemplate, value: unknown): unknown {
  const live = (id: unknown) =>
    typeof id === 'string' && property.options.some((option) => option.id === id);
  switch (property.type) {
    case 'select':
      return value === '' || live(value) ? value : undefined;
    case 'multiSelect':
      return Array.isArray(value) ? value.filter(live) : undefined;
    case 'checkbox':
      return value === 'true' || value === 'false' ? value : undefined;
    case 'date':
      return value === null ||
        (typeof value === 'object' && 'from' in value && typeof value.from === 'string')
        ? value
        : undefined;
    default:
      return typeof value === 'string' && (ENTRY[property.type]?.(value) ?? true)
        ? value
        : undefined;
  }
}

/** The assignment with only the options its select still has; none once none is left. */
function drawn(
  assignment: RandomAssignment | undefined,
  properties: Properties,
  setOtherwise: (propertyId: string) => boolean,
): RandomAssignment | undefined {
  const property = assignment ? properties.get(assignment.propertyId) : undefined;
  if (!assignment || property?.type !== 'select' || setOtherwise(assignment.propertyId)) {
    return undefined;
  }
  const optionIds = [...new Set(assignment.optionIds)].filter((id) => isValueOf(property, id));
  return optionIds.length > 0 ? { ...assignment, optionIds } : undefined;
}

/**
 * The settings less what names what the board's `properties` no longer have:
 * a question of a property gone or of a kind a form does not ask for; the
 * earlier answer a question waits for, once that question or its option is
 * gone (the question is then shown always, as the editor shows it); a value
 * set unasked of such a property or of another kind than it has now, and the
 * options a choice set unasked no longer has; the options drawn that the
 * property no longer has, and the draw once none is left.
 */
export function prunedSettings(
  settings: BoardFormSettings,
  properties: readonly PropertyTemplate[],
): BoardFormSettings {
  const byId: Properties = new Map(properties.map((property) => [property.id, property]));
  const askable = (id: string) => {
    const property = byId.get(id);
    return property && isAskedType(property.type) ? property : undefined;
  };
  const fields: FormField[] = [];
  for (const field of settings.fields) {
    if (!askable(field.propertyId) || fields.some((kept) => kept.propertyId === field.propertyId)) {
      continue;
    }
    const condition = field.showWhen;
    const holds =
      !condition ||
      (fields.some((kept) => kept.propertyId === condition.propertyId) &&
        isValueOf(byId.get(condition.propertyId), condition.equalsOptionId));
    fields.push(holds ? field : { ...field, showWhen: undefined });
  }
  const asked = new Set(fields.map((field) => field.propertyId));
  const defaultProperties: Record<string, unknown> = {};
  for (const [id, value] of Object.entries(settings.defaultProperties)) {
    const property = askable(id);
    const kept = property && !asked.has(id) ? fitted(property, value) : undefined;
    if (kept !== undefined) defaultProperties[id] = kept;
  }
  const randomAssignment = drawn(
    settings.randomAssignment,
    byId,
    (id) => asked.has(id) || id in defaultProperties,
  );
  return { ...settings, fields, defaultProperties, randomAssignment };
}

/** The day `now` is on where the admin is, as a date input writes it: `YYYY-MM-DD`. */
export function localDay(now: Date = new Date()): string {
  const two = (value: number) => String(value).padStart(2, '0');
  return `${String(now.getFullYear())}-${two(now.getMonth() + 1)}-${two(now.getDate())}`;
}
