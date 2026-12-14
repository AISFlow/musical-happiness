<!--
  What a property computes, or where its due days end, as the second page of
  its menu (`PropertyMenu`): loaded as its own chunk the first time.

  - A formula is written in a text field and tried on the board as it is
    typed (`previewBoardFormula`), a moment after the last key: the type it
    comes to and a value of it, or what is wrong and where. An answer to an
    older text is dropped. It is stored when saved, and only when the server
    found nothing wrong with it.
  - A rollup chooses what it gathers (sub-cards, the reader's time entries),
    what it comes to, and the property it reads where the calculation needs
    one.
  - A date property chooses the zone its whole days end in as deadlines:
    the reader's, UTC, or Anywhere on Earth (UTC-12). Stored at once.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { displayComputed } from '$lib/logic/computed.svelte.ts';
  import type { DeadlineTzMode, PropertyTemplate, RollupSettings } from '$lib/logic/wire.ts';
  import { regional } from '$lib/regional.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import { reasonLine } from '$lib/state/problem-line.ts';
  import type {
    FormulaError,
    FormulaErrorKind,
    FormulaPreview,
    FormulaType,
  } from '$lib/state/computed-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  import { setPropertySettings } from './property-actions.ts';

  interface Props {
    board: BoardStore;
    template: PropertyTemplate;
    onDone: () => void;
  }

  let { board, template, onDone }: Props = $props();

  const FORMULA_MAX_CHARS = 1000;
  const PREVIEW_AFTER_MS = 300;
  const SELECT =
    'min-h-touch w-full min-w-0 rounded-lg border border-input-border bg-transparent px-2.5 text-base fine:md:text-sm';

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
  const SOURCES: { value: RollupSettings['source']; label: () => string }[] = [
    { value: 'subCards', label: m.rollup_source_subCards },
    { value: 'timeEntries', label: m.rollup_source_timeEntries },
  ];
  type Aggregate = RollupSettings['aggregate'];
  const AGGREGATES: Record<RollupSettings['source'], { value: Aggregate; label: () => string }[]> =
    {
      subCards: [
        { value: 'count', label: m.rollup_aggregate_count },
        { value: 'completedPercent', label: m.rollup_aggregate_completedPercent },
        { value: 'sum', label: m.rollup_aggregate_sum },
        { value: 'average', label: m.rollup_aggregate_average },
        { value: 'min', label: m.rollup_aggregate_min },
        { value: 'max', label: m.rollup_aggregate_max },
      ],
      timeEntries: [
        { value: 'loggedHours', label: m.rollup_aggregate_loggedHours },
        { value: 'remainingHours', label: m.rollup_aggregate_remainingHours },
        { value: 'varianceHours', label: m.rollup_aggregate_varianceHours },
      ],
    };
  const MODES: { value: DeadlineTzMode; label: () => string }[] = [
    { value: 'local', label: m.deadline_mode_local },
    { value: 'utc', label: m.deadline_mode_utc },
    { value: 'aoe', label: m.deadline_mode_aoe },
  ];

  // The formula as it is being written, and what the server says of it.
  let draft = $state(untrack(() => template.formula ?? ''));
  let preview = $state.raw<FormulaPreview | undefined>(undefined);
  let checking = $state(false);
  let failed = $state(false);
  let saving = $state(false);
  let saveError = $state('');
  let asked = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  const workspaceId = $derived(board.workspace.info?.id ?? '');
  const context = $derived({
    locale: board.workspace.locale,
    timeZone: regional(board.workspace.locale).timeZone,
  });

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
    saveError = '';
    if (text.trim() === '') {
      [preview, checking, failed] = [undefined, false, false];
      return;
    }
    checking = true;
    timer = setTimeout(() => void check(text), PREVIEW_AFTER_MS);
  }

  untrack(() => {
    if (template.type === 'formula' && draft !== '') schedule(draft);
  });
  $effect(() => () => {
    clearTimeout(timer);
    asked += 1;
  });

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

  const said = $derived.by(() => {
    if (checking) return m.formula_checking();
    if (failed) return m.formula_preview_failed();
    if (!preview) return '';
    if (preview.error) {
      return m.formula_error({ reason: reasonOf(preview.error), at: preview.error.at + 1 });
    }
    const type = preview.valueType ? (lookup(TYPES, preview.valueType)?.() ?? '') : '';
    const sample = Object.values(preview.values)[0];
    return sample
      ? m.formula_comes_to_sample({ type, value: displayComputed(sample, context) })
      : m.formula_comes_to({ type });
  });
  const clearing = $derived(draft.trim() === '' && Boolean(template.formula?.trim()));
  const savable = $derived(
    !saving && !checking && !failed && (clearing || (preview !== undefined && !preview.error)),
  );

  async function saveSettings(
    settings: Pick<PropertyTemplate, 'formula' | 'rollup' | 'deadlineTzMode'>,
  ): Promise<void> {
    if (saving) return;
    saving = true;
    saveError = '';
    const lastProblemId = board.workspace.problems.reduce(
      (max, problem) => Math.max(max, problem.id),
      0,
    );
    try {
      if (await setPropertySettings(board, template.id, settings)) {
        onDone();
      } else {
        const added = [...board.workspace.problems]
          .reverse()
          .find((problem) => problem.id > lastProblemId && problem.action === 'save');
        saveError = reasonLine(added?.error) ?? m.app_problem_save();
      }
    } catch (error) {
      saveError = reasonLine(error) ?? m.app_problem_save();
    } finally {
      saving = false;
    }
  }

  async function saveFormula(): Promise<void> {
    if (!savable) return;
    await saveSettings({ formula: draft.trim() === '' ? undefined : draft });
  }

  // The rollup as it is being chosen.
  let rollup = $state<RollupSettings>(
    untrack(() => template.rollup ?? { source: 'subCards', aggregate: 'count' }),
  );
  const needsProperty = $derived(
    !['count', 'completedPercent', 'loggedHours'].includes(rollup.aggregate),
  );
  function readableFor(aggregate: Aggregate): PropertyTemplate[] {
    const allowsDate = aggregate === 'min' || aggregate === 'max';
    return (board.board?.cardProperties ?? []).filter(
      (other) =>
        other.id !== template.id &&
        (other.type === 'number' ||
          other.type === 'formula' ||
          other.type === 'rollup' ||
          (allowsDate &&
            (other.type === 'date' ||
              other.type === 'createdTime' ||
              other.type === 'updatedTime'))),
    );
  }
  const readable = $derived(readableFor(rollup.aggregate));
  const validProperty = $derived(
    !needsProperty || readable.some((other) => other.id === rollup.propertyId),
  );

  function chooseSource(source: RollupSettings['source']): void {
    saveError = '';
    rollup = { source, aggregate: AGGREGATES[source][0]?.value ?? 'count' };
  }

  function chooseAggregate(aggregate: Aggregate): void {
    saveError = '';
    const allowed = readableFor(aggregate);
    const keep =
      rollup.propertyId !== undefined && allowed.some((other) => other.id === rollup.propertyId);
    const { propertyId: _dropped, ...rest } = rollup;
    rollup = keep ? { ...rest, aggregate, propertyId: rollup.propertyId } : { ...rest, aggregate };
  }

  async function saveRollup(): Promise<void> {
    if (!validProperty) return;
    const { propertyId, ...rest } = rollup;
    await saveSettings({
      rollup: needsProperty && propertyId ? { ...rest, propertyId } : rest,
    });
  }
</script>

<div class="flex flex-col gap-2 p-1" data-testid="computed-settings">
  {#if template.type === 'formula'}
    <label class="grid gap-1 text-sm">
      {m.formula_label()}
      <Textarea
        class="min-h-16 font-mono text-base fine:md:text-sm"
        value={draft}
        maxlength={FORMULA_MAX_CHARS}
        spellcheck={false}
        autocomplete="off"
        data-testid="formula-text"
        oninput={(event: Event & { currentTarget: HTMLTextAreaElement }) => {
          draft = event.currentTarget.value;
          schedule(draft);
        }}
      />
    </label>
    <p class="text-xs text-muted-foreground">{m.formula_hint()}</p>
    <p
      class={['text-sm', preview?.error || failed ? 'text-destructive' : 'text-muted-foreground']}
      aria-live="polite"
      data-testid="formula-preview"
    >
      {said}
    </p>
    <Button size="sm" disabled={!savable} data-testid="formula-save" onclick={saveFormula}>
      {m.formula_save()}
    </Button>
  {:else if template.type === 'rollup'}
    <label class="grid min-w-0 gap-1 text-sm">
      {m.rollup_source()}
      <select
        class={SELECT}
        value={rollup.source}
        data-testid="rollup-source"
        onchange={(event) => {
          chooseSource(event.currentTarget.value as RollupSettings['source']);
        }}
      >
        {#each SOURCES as source (source.value)}
          <option value={source.value}>{source.label()}</option>
        {/each}
      </select>
    </label>
    <label class="grid min-w-0 gap-1 text-sm">
      {m.rollup_aggregate()}
      <select
        class={SELECT}
        value={rollup.aggregate}
        data-testid="rollup-aggregate"
        onchange={(event) => {
          chooseAggregate(event.currentTarget.value as Aggregate);
        }}
      >
        {#each AGGREGATES[rollup.source] as aggregate (aggregate.value)}
          <option value={aggregate.value}>{aggregate.label()}</option>
        {/each}
      </select>
    </label>
    {#if needsProperty}
      <label class="grid min-w-0 gap-1 text-sm">
        {rollup.source === 'timeEntries' ? m.rollup_property_estimate() : m.rollup_property()}
        <select
          class={SELECT}
          value={rollup.propertyId ?? ''}
          data-testid="rollup-property"
          onchange={(event) => {
            saveError = '';
            rollup = { ...rollup, propertyId: event.currentTarget.value };
          }}
        >
          <option value="" disabled></option>
          {#each readable as other (other.id)}
            <option value={other.id}>{other.name}</option>
          {/each}
        </select>
      </label>
    {/if}
    <Button
      size="sm"
      disabled={saving || !validProperty}
      data-testid="rollup-save"
      onclick={saveRollup}
    >
      {m.rollup_save()}
    </Button>
  {:else if template.type === 'date'}
    <div role="radiogroup" aria-label={m.property_settings_deadline()} class="flex flex-col">
      {#each MODES as mode (mode.value)}
        <label class="flex min-h-8 items-center gap-2 rounded-sm px-2 py-1 hover:bg-muted">
          <input
            type="radio"
            name="deadline-mode"
            value={mode.value}
            checked={(template.deadlineTzMode ?? 'local') === mode.value}
            disabled={saving}
            data-testid="deadline-mode-{mode.value}"
            onchange={() => {
              void saveSettings({ deadlineTzMode: mode.value });
            }}
          />
          <span class="min-w-0 flex-1 truncate">{mode.label()}</span>
        </label>
      {/each}
    </div>
  {/if}
  <p class="text-sm text-destructive empty:hidden" role="alert" data-testid="computed-save-error">
    {saveError}
  </p>
</div>
