/**
 * What the writes of a block's fields came to, where a write may be refused for
 * room or pace (`keepsWhatWasWritten`) and its values kept to be sent again.
 *
 * Every write of a block takes a place among them when the reader begins it
 * (`begin`): a single edit, a change of several cards at once, an undo. That
 * place, not when the server answered, says which of two values of a field is
 * the reader's later word:
 *
 * - A value is kept per field, with the place of the write that wrote it.
 * - A field a write begun later stored is no longer kept; nor is a value kept
 *   when a write begun later already stored or kept the field.
 * - A kept value is sent again only once no write of its field begun after it
 *   is under way: that write's answer says whether it is still to be sent.
 */

/** A value kept unsaved: the place of the write that wrote it, and whether it told nobody. */
export interface KeptValue {
  value: unknown;
  order: number;
  quiet: boolean;
}

interface Field {
  /** The places of the writes of the field under way. */
  under: Set<number>;
  /** The place of the latest write of the field the server stored. */
  stored: number;
  kept?: KeptValue;
}

export class KeptFields {
  #begun = 0;
  readonly #blocks = new Map<string, Map<string, Field>>();

  /** A write of `fields` of `id` begins: its place among the writes. */
  begin(id: string, fields: Iterable<string>): number {
    this.#begun += 1;
    this.under(id, fields, this.#begun);
    return this.#begun;
  }

  /** A write of `fields` of `id` at the place `order` is under way: one begun anew, or sent again. */
  under(id: string, fields: Iterable<string>, order: number): void {
    for (const field of fields) this.#field(id, field).under.add(order);
  }

  /** The write at `order` stored `fields`: a value kept from a write begun no later gives way. */
  stored(id: string, fields: Iterable<string>, order: number): void {
    for (const name of fields) {
      const field = this.#field(id, name);
      field.under.delete(order);
      field.stored = Math.max(field.stored, order);
      if (field.kept && field.kept.order <= order) field.kept = undefined;
    }
    this.#tidy(id);
  }

  /**
   * The write at `order` of `fields` was not stored; of `values`, those of a write
   * the server did not read, each is kept unless a write begun later stored or kept
   * its field.
   */
  ended(
    id: string,
    fields: Iterable<string>,
    order: number,
    values: ReadonlyMap<string, unknown> = new Map(),
    quiet = false,
  ): void {
    for (const name of fields) this.#field(id, name).under.delete(order);
    for (const [name, value] of values) {
      const field = this.#field(id, name);
      if (field.stored > order || (field.kept && field.kept.order > order)) continue;
      field.kept = { value, order, quiet };
    }
    this.#tidy(id);
  }

  /** Whether a value of `id` is kept. */
  has(id: string): boolean {
    return [...(this.#blocks.get(id)?.values() ?? [])].some((field) => field.kept);
  }

  /** The kept values of `id`, by field. */
  kept(id: string): Map<string, KeptValue> {
    const kept = new Map<string, KeptValue>();
    for (const [name, field] of this.#blocks.get(id) ?? []) {
      if (field.kept) kept.set(name, field.kept);
    }
    return kept;
  }

  /**
   * The kept values of `id` that no write begun after them is writing: those shown
   * over what the server says, and those to send again now.
   */
  ready(id: string): Map<string, KeptValue> {
    const ready = new Map<string, KeptValue>();
    for (const [name, field] of this.#blocks.get(id) ?? []) {
      const kept = field.kept;
      if (kept && ![...field.under].some((order) => order > kept.order)) ready.set(name, kept);
    }
    return ready;
  }

  /** `id` is gone: nothing of it is kept. */
  forget(id: string): void {
    for (const field of this.#blocks.get(id)?.values() ?? []) field.kept = undefined;
    this.#tidy(id);
  }

  #field(id: string, name: string): Field {
    let fields = this.#blocks.get(id);
    if (!fields) {
      fields = new Map();
      this.#blocks.set(id, fields);
    }
    let field = fields.get(name);
    if (!field) {
      field = { under: new Set(), stored: 0 };
      fields.set(name, field);
    }
    return field;
  }

  /** A field nothing writes and nothing keeps says nothing a write begun later needs. */
  #tidy(id: string): void {
    const fields = this.#blocks.get(id);
    if (!fields) return;
    for (const [name, field] of fields) {
      if (field.under.size === 0 && !field.kept) fields.delete(name);
    }
    if (fields.size === 0) this.#blocks.delete(id);
  }
}
