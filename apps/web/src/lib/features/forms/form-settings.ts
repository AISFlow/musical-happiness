/**
 * A form's settings as the editor opens and saves them: less what names what
 * the board no longer has, so that saving is never refused for what the admin
 * did not change (`prunedSettings` as it opens, `sentSettings` as it saves,
 * which keeps what the admin typed); and the day a date set unasked starts on,
 * where the admin is (`localDay`). The server checks what is left
 * (`BoardFormSettings::check`). And the form those settings make for whoever fills
 * it in (`formShown`).
 */
import { isAskedType } from '$lib/logic/intake-form.ts';
import { isEmailEntry, isNumberEntry, isUrlEntry } from '$lib/logic/property-entry.ts';
import type { PropertyTemplate } from '$lib/logic/wire.ts';
import type {
  BoardFormSettings,
  FormField,
  PublicForm,
  RandomAssignment,
} from '$lib/state/board-form-types.ts';

import { isValueOf, settledFields, type Properties } from './form-rules.ts';

/** What a text set unasked must be for a property of a kind that takes texts. */
const ENTRY: Partial<Record<PropertyTemplate['type'], (text: string) => boolean>> = {
  number: isNumberEntry,
  email: isEmailEntry,
  url: isUrlEntry,
};

/** Whether a property of the kind `property` has now takes `text` as its value. */
function takes(property: PropertyTemplate, text: string): boolean {
  return ENTRY[property.type]?.(text) ?? true;
}

/** Which texts set unasked are kept: those `property` takes, or every one. */
type TextsKept = (property: PropertyTemplate, text: string) => boolean;

/** What becomes of a question that no answer can show any more. */
type Unreachable = 'kept' | 'dropped';

/**
 * The value set unasked as it still fits `property`, as the server takes it
 * (a text of a property that became a number, say, no longer does, unless
 * `kept` keeps it); `undefined` where it does not.
 */
function fitted(property: PropertyTemplate, value: unknown, kept: TextsKept): unknown {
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
      return typeof value === 'string' && kept(property, value) ? value : undefined;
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
 * The settings as the editor opens them, less what names what the board's
 * `properties` no longer have: a question of a property gone or of a kind a
 * form does not ask for; each rule that says nothing any more, once the
 * question or the option it names is gone (`settledFields`); a value set unasked
 * of such a property or of another kind than it has now, and the options a
 * choice set unasked no longer has; the options drawn that the property no
 * longer has, and the draw once none is left. A question that no answer can show
 * any more is kept with its rules as they are: the editor says so, and its admin
 * mends them or lets it go.
 */
export function prunedSettings(
  settings: BoardFormSettings,
  properties: readonly PropertyTemplate[],
): BoardFormSettings {
  return pruned(settings, properties, takes, 'kept');
}

/**
 * The settings as the editor sends them: less what names what the board's
 * `properties` no longer have, as `prunedSettings`, but with every text set
 * unasked as the admin left it, so that one its property does not take is
 * refused where it is (`/defaultProperties/<id>`) rather than dropped unseen,
 * and without the questions that no answer can show, as the form goes already.
 */
export function sentSettings(
  settings: BoardFormSettings,
  properties: readonly PropertyTemplate[],
): BoardFormSettings {
  return pruned(settings, properties, () => true, 'dropped');
}

function pruned(
  settings: BoardFormSettings,
  properties: readonly PropertyTemplate[],
  kept: TextsKept,
  unreachable: Unreachable,
): BoardFormSettings {
  const byId: Properties = new Map(properties.map((property) => [property.id, property]));
  const askable = (id: string) => {
    const property = byId.get(id);
    return property && isAskedType(property.type) ? property : undefined;
  };
  const named: FormField[] = [];
  for (const field of settings.fields) {
    const again = named.some((one) => one.propertyId === field.propertyId);
    if (askable(field.propertyId) && !again) named.push(field);
  }
  const fields = settledFields(named, byId).flatMap(
    ({ field, left }) => left ?? (unreachable === 'kept' ? field : []),
  );
  const asked = new Set(fields.map((field) => field.propertyId));
  const defaultProperties: Record<string, unknown> = {};
  for (const [id, value] of Object.entries(settings.defaultProperties)) {
    const property = askable(id);
    const fit = property && !asked.has(id) ? fitted(property, value, kept) : undefined;
    if (fit !== undefined) defaultProperties[id] = fit;
  }
  const randomAssignment = drawn(
    settings.randomAssignment,
    byId,
    (id) => asked.has(id) || id in defaultProperties,
  );
  return { ...settings, fields, defaultProperties, randomAssignment };
}

/**
 * The form whoever holds its address would read once `settings` were saved, as the server
 * makes it (`PublicBoardForm::of`), less the digest of its consent and the badge, which are
 * the server's to give.
 */
export function formShown(
  settings: BoardFormSettings,
  properties: readonly PropertyTemplate[],
): PublicForm {
  const { fields, ...sent } = sentSettings(settings, properties);
  return {
    title: sent.title.trim(),
    description: sent.description,
    titleFieldLabel: sent.titleFieldLabel,
    submitLabel: sent.submitLabel,
    thankYouMessage: sent.thankYouMessage,
    consentRequired: sent.consentRequired,
    consentText: sent.consentText,
    fields: fields.flatMap((field) => {
      const property = properties.find(({ id }) => id === field.propertyId);
      if (!property || !isAskedType(property.type)) return [];
      const { type, name, options } = property;
      const chooses = type === 'select' || type === 'multiSelect';
      return {
        ...field,
        label: field.label.trim() === '' ? name : field.label,
        type,
        options: chooses ? options : [],
      };
    }),
  };
}

/** The day `now` is on where the admin is, as a date input writes it: `YYYY-MM-DD`. */
export function localDay(now: Date = new Date()): string {
  const two = (value: number) => String(value).padStart(2, '0');
  return `${String(now.getFullYear())}-${two(now.getMonth() + 1)}-${two(now.getDate())}`;
}
