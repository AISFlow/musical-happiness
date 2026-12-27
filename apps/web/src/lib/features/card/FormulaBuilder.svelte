<!--
  Where a formula is written: the text, chips that put a property or a function
  at the caret, and ready-made formulas of the board's own properties.

  It is tried on the board as it is typed (`previewBoardFormula`), a moment
  after the last key: the type it comes to and its value on up to three cards,
  or what is wrong, with the character it is at. An answer to an older text is
  dropped. It is stored when saved, and only when the server found nothing
  wrong with it.
-->
<script lang="ts">
  import { tick, untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { displayComputed } from '$lib/logic/computed.svelte.ts';
  import {
    errorPlace,
    formulaPresets,
    formulaProperties,
    FUNCTION_CHIPS,
    insertCall,
    insertText,
    propertyReference,
    type PresetId,
    type Written,
  } from '$lib/logic/computed-formula.ts';
  import type { PropertyTemplate } from '$lib/logic/wire.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import type {
    FormulaError,
    FormulaErrorKind,
    FormulaPreview,
    FormulaType,
  } from '$lib/state/computed-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  interface Props {
    board: BoardStore;
    template: PropertyTemplate;
    saving: boolean;
    /** Called at each change of the text: what was said of the last save is over. */
    onEdit: () => void;
    onSave: (formula: string | undefined) => void;
  }

  let { board, template, saving, onEdit, onSave }: Props = $props();

  const FORMULA_MAX_CHARS = 1000;
  const PREVIEW_AFTER_MS = 300;
  const SAMPLE_CARDS = 3;
  const CHIP =
    'h-7 max-w-full shrink-0 truncate rounded-full border border-input-border px-2 text-xs text-muted-foreground outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring roomy:h-touch';
  const uid = $props.id();

  const TYPES: Record<FormulaType, () => string> = {
    number: m.formula_type_number,
    text: m.formula_type_text,
    bool: m.formula_type_bool,
    date: m.formula_type_date,
  };
  const ERRORS: Record<FormulaErrorKind, () => string> = {
    tooLong: m.formula_error_tooLong,
    syntax: m.formula_error_syntax,
    tooDeep: m.formula_error_tooDeep,
    tooManyNodes: m.formula_error_tooManyNodes,
    unknownFunction: m.formula_error_unknownFunction,
    arity: m.formula_error_arity,
    unknownProperty: m.formula_error_unknownProperty,
    ambiguousProperty: m.formula_error_ambiguousProperty,
    unsupportedProperty: m.formula_error_unsupportedProperty,
    typeMismatch: m.formula_error_typeMismatch,
    cycle: m.formula_error_cycle,
  };
  const PRESETS: Record<
    PresetId,
    { label: () => string; needs: (inputs: { preset: string }) => string }
  > = {
    countdown: { label: m.formula_preset_countdown, needs: m.formula_preset_needs_date },
    overdue: { label: m.formula_preset_overdue, needs: m.formula_preset_needs_date },
    variance: { label: m.formula_preset_variance, needs: m.formula_preset_needs_numbers },
    leadTime: { label: m.formula_preset_leadTime, needs: m.formula_preset_needs_dates },
  };

  // The formula as it is being written, and what the server says of it.
  let draft = $state(untrack(() => template.formula ?? ''));
  let preview = $state.raw<FormulaPreview | undefined>(undefined);
  let checking = $state(false);
  let failed = $state(false);
  let field = $state<HTMLTextAreaElement | null>(null);
  /** Whether the caret was ever put in the field: before, a chip goes to its end. */
  let entered = false;
  let asked = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  const workspaceId = $derived(board.workspace.info?.id ?? '');
  const context = $derived({
    locale: board.workspace.locale,
    timeZone: board.workspace.regional.timeZone,
  });
  const all = $derived(board.board?.cardProperties ?? []);
  const named = $derived(formulaProperties(all, template.id));
  const presets = $derived(
    formulaPresets(
      { all, ownId: template.id, dueId: board.board?.dueDatePropertyId },
      { late: m.formula_word_late(), onTime: m.formula_word_on_time() },
    ),
  );

  const ready = $derived(
    presets.flatMap(({ id, formula }) =>
      formula === undefined
        ? []
        : [
            {
              key: id,
              text: PRESETS[id].label(),
              hint: formula,
              put: () => {
                put(() => ({ text: formula, start: formula.length, end: formula.length }));
              },
            },
          ],
    ),
  );
  /** The ready-made formulas the board has no properties for, each with what it needs. */
  const missing = $derived(
    presets.flatMap(({ id, formula }) =>
      formula === undefined ? [PRESETS[id].needs({ preset: PRESETS[id].label() })] : [],
    ),
  );

  async function check(text: string): Promise<void> {
    asked += 1;
    const asking = asked;
    const make = board.workspace.backend.computed;
    if (!make || text.trim() === '') {
      [preview, checking, failed] = [undefined, false, false];
      return;
    }
    try {
      const answer = await (await make()).preview(workspaceId, board.boardId, text, template.id);
      if (asking === asked) [preview, failed] = [answer, false];
    } catch {
      if (asking === asked) [preview, failed] = [undefined, true];
    } finally {
      if (asking === asked) checking = false;
    }
  }

  function schedule(text: string): void {
    clearTimeout(timer);
    // An answer to the text before this one, still on its way, is not this text's.
    asked += 1;
    if (text.trim() === '') {
      [preview, checking, failed] = [undefined, false, false];
      return;
    }
    checking = true;
    timer = setTimeout(() => void check(text), PREVIEW_AFTER_MS);
  }

  untrack(() => {
    if (draft !== '') schedule(draft);
  });
  $effect(() => () => {
    clearTimeout(timer);
    asked += 1;
  });
  // The server counts days in the reader's time zone: in another, the text is tried again.
  let triedIn = untrack(() => context.timeZone);
  $effect(() => {
    const { timeZone } = context;
    if (timeZone === triedIn) return;
    triedIn = timeZone;
    untrack(() => {
      schedule(draft);
    });
  });

  function write(text: string): void {
    draft = text;
    onEdit();
    schedule(text);
  }

  async function select(start: number, end: number): Promise<void> {
    await tick();
    field?.focus();
    field?.setSelectionRange(start, end);
  }

  /** Puts what `change` makes of the text and its selection in the field. */
  function put(change: (written: Written) => Written): void {
    const [start, end] =
      field && entered ? [field.selectionStart, field.selectionEnd] : [draft.length, draft.length];
    const next = change({ text: draft, start, end });
    write(next.text);
    void select(next.start, next.end);
  }

  const lookup = (
    table: Readonly<Record<string, () => string>>,
    key: string,
  ): (() => string) | undefined => (Object.hasOwn(table, key) ? table[key] : undefined);

  /** What is wrong, with the types a mismatch met where the server names them. */
  function reasonOf(error: FormulaError): string {
    const { expected, found } = error;
    const fallback = (lookup(ERRORS, error.kind) ?? m.formula_preview_failed)();
    if (error.kind !== 'typeMismatch' || found === undefined) return fallback;
    const met = lookup(TYPES, found)?.();
    if (met === undefined) return fallback;
    if (expected === undefined) return m.formula_error_typeMismatch_found({ found: met });
    const want = lookup(TYPES, expected)?.();
    return want === undefined
      ? m.formula_error_typeMismatch_found({ found: met })
      : m.formula_error_typeMismatch_types({ expected: want, found: met });
  }

  // What the text before this one came to is not shown of it.
  const answer = $derived(checking ? undefined : preview);
  const wrong = $derived(answer?.error && errorPlace(draft, answer.error.at));
  const samples = $derived(
    Object.entries(answer?.values ?? {})
      .flatMap(([cardId, value]) => {
        const card = board.card(cardId);
        return card ? [{ card, value: displayComputed(value, context) }] : [];
      })
      .slice(0, SAMPLE_CARDS),
  );
  const said = $derived.by(() => {
    if (checking) return m.formula_checking();
    if (failed) return m.formula_preview_failed();
    if (!answer) return '';
    if (answer.error) {
      return m.formula_error({ reason: reasonOf(answer.error), at: answer.error.at + 1 });
    }
    const type = answer.valueType ? (lookup(TYPES, answer.valueType)?.() ?? '') : '';
    // A card the board has not read yet has a value and no title to list it by.
    const untitled = samples.length === 0 ? Object.values(answer.values)[0] : undefined;
    return untitled
      ? m.formula_comes_to_sample({ type, value: displayComputed(untitled, context) })
      : m.formula_comes_to({ type });
  });
  const clearing = $derived(draft.trim() === '' && Boolean(template.formula?.trim()));
  const savable = $derived(
    !saving && !checking && !failed && (clearing || (preview !== undefined && !preview.error)),
  );
</script>

<label class="grid gap-1 text-sm">
  {m.formula_label()}
  <Textarea
    bind:ref={field}
    class="min-h-16 font-mono text-base fine:md:text-sm"
    value={draft}
    maxlength={FORMULA_MAX_CHARS}
    spellcheck={false}
    autocomplete="off"
    aria-invalid={wrong ? true : undefined}
    aria-describedby="{uid}-said"
    data-testid="formula-text"
    onfocus={() => {
      entered = true;
    }}
    oninput={(event: Event & { currentTarget: HTMLTextAreaElement }) => {
      write(event.currentTarget.value);
    }}
  />
</label>
<p
  id="{uid}-said"
  class={['text-sm', wrong || failed ? 'text-destructive' : 'text-muted-foreground']}
  aria-live="polite"
  data-testid="formula-preview"
>
  {said || m.formula_hint()}
</p>
{#if wrong}
  <button
    type="button"
    class="truncate rounded-md bg-muted px-2 py-1 text-left font-mono text-xs roomy:min-h-touch"
    aria-label={m.formula_error_show()}
    data-testid="formula-error-place"
    onclick={() => void select(wrong.start, wrong.end)}
  >
    {wrong.before}<mark class="rounded bg-destructive/15 text-destructive">
      {wrong.found.trim() || '␣'}
    </mark>{wrong.after}
  </button>
{/if}
{#if samples.length > 0}
  <ul
    class="flex flex-col gap-1 text-xs"
    aria-label={m.formula_samples()}
    data-testid="formula-samples"
  >
    {#each samples as sample (sample.card.id)}
      <li class="flex items-center gap-2">
        <span class="min-w-0 flex-1 truncate text-muted-foreground">
          {sample.card.title || m['KanbanCard.untitled']()}
        </span>
        <span class="max-w-full min-w-0 truncate tabular-nums">{sample.value}</span>
      </li>
    {/each}
  </ul>
{/if}

<Button
  size="sm"
  disabled={!savable}
  data-testid="formula-save"
  onclick={() => {
    if (savable) onSave(draft.trim() === '' ? undefined : draft);
  }}
>
  {m.formula_save()}
</Button>

{#snippet chips(
  label: string,
  id: string,
  items: { key: string; text: string; hint?: string; put: () => void }[],
)}
  <div role="group" aria-label={label} class="flex flex-col gap-1" data-testid={id}>
    <p class="text-xs text-muted-foreground" aria-hidden="true">{label}</p>
    <div class="flex flex-wrap gap-1">
      {#each items as item (item.key)}
        <button
          type="button"
          class={CHIP}
          title={item.hint}
          data-chip={item.key}
          onclick={item.put}
        >
          {item.text}
        </button>
      {/each}
    </div>
  </div>
{/snippet}

{#if ready.length > 0}
  {@render chips(m.formula_presets(), 'formula-presets', ready)}
{/if}
{#each missing as needs (needs)}
  <p class="text-xs text-muted-foreground">{needs}</p>
{/each}
{#if named.length > 0}
  {@render chips(
    m.formula_insert_property(),
    'formula-properties',
    named.map((property) => ({
      key: property.id,
      text: property.name || property.id,
      put: () => {
        put((written) => insertText(written, propertyReference(property, all)));
      },
    })),
  )}
{/if}
{@render chips(
  m.formula_insert_function(),
  'formula-functions',
  FUNCTION_CHIPS.map((chip) => ({
    key: chip.name,
    text: chip.name,
    hint: `${chip.name}(${chip.takes})`,
    put: () => {
      put((written) => insertCall(written, chip));
    },
  })),
)}
