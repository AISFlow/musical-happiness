<!--
  Many chapters and lectures at once, for editors: from a syllabus pasted as a
  lecture site shows it, counted out as a numbered series, or from a preset to
  change. What was read is listed first (`BulkLecturePreview`), and made one after
  the other in that order (`LectureBatch`). Where one cannot be made it stops, says
  how many there are now, and keeps the rest listed to go on with: where the list
  came from cannot be changed then, but by starting over.
-->
<script lang="ts">
  import { onDestroy, tick, untrack } from 'svelte';

  import ListPlusIcon from '@lucide/svelte/icons/list-plus';
  import XIcon from '@lucide/svelte/icons/x';

  import CloseGuardDialog from '$lib/components/close-guard/CloseGuardDialog.svelte';
  import { provideCloseGuard } from '$lib/components/close-guard/close-guard.svelte.ts';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { page } from '$lib/layout/room.svelte.ts';
  import {
    AMOUNT_UNITS,
    isValidUnitAmount,
    UNIT_AMOUNT_MAX,
    UNIT_AMOUNT_MIN,
    type AmountUnit,
  } from '$lib/logic/course-schedule.ts';
  import {
    CHAPTER_BATCH_MAX,
    isTooMany,
    LECTURE_BATCH_MAX,
    LECTURE_SYLLABUS_MAX_LINES,
    lectureSeries,
    parseLectureSyllabus,
    seriesIssue,
    syllabusTotals,
    type SyllabusItem,
    type SyllabusReading,
  } from '$lib/logic/lecture-syllabus.ts';
  import type { CourseStore } from '$lib/state/course.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  import BulkLecturePreview from './BulkLecturePreview.svelte';
  import { amountUnitLabel, minutesText } from './course-schedule-labels.ts';
  import { LectureBatch, type Listed } from './lecture-batch.svelte.ts';

  interface Props {
    open: boolean;
    course: CourseStore;
  }

  let { open = $bindable(), course }: Props = $props();

  type Mode = 'paste' | 'series' | 'preset';
  const MODES: readonly { id: Mode; label: () => string }[] = [
    { id: 'paste', label: m.course_bulk_mode_paste },
    { id: 'series', label: m.course_bulk_mode_series },
    { id: 'preset', label: m.course_bulk_mode_preset },
  ];
  const PRESETS: readonly { id: string; label: () => string; syllabus: () => string }[] = [
    {
      id: 'korean',
      label: m.course_bulk_preset_korean,
      syllabus: m.course_bulk_preset_korean_list,
    },
    { id: 'math', label: m.course_bulk_preset_math, syllabus: m.course_bulk_preset_math_list },
    {
      id: 'english',
      label: m.course_bulk_preset_english,
      syllabus: m.course_bulk_preset_english_list,
    },
    {
      id: 'inquiry',
      label: m.course_bulk_preset_inquiry,
      syllabus: m.course_bulk_preset_inquiry_list,
    },
    { id: 'mock', label: m.course_bulk_preset_mock, syllabus: m.course_bulk_preset_mock_list },
  ];
  /** The chapter to add to: none, one still to be made, or the identifier of one there is. */
  const [NO_CHAPTER, NEW_CHAPTER] = ['', 'new'];
  const FIELD =
    'h-8 w-full min-w-0 rounded-lg border border-input-border bg-transparent px-2.5 text-base roomy:min-h-touch fine:md:text-sm';

  interface Series {
    from: number | null;
    to: number | null;
    name: string;
    amount: number | null;
    amountUnit: AmountUnit;
    chapter: string;
    chapterName: string;
  }
  const newSeries = (): Series => ({
    from: 1,
    to: 10,
    name: '',
    amount: null,
    amountUnit: 'minutes',
    chapter: NO_CHAPTER,
    chapterName: m.course_new_chapter_title(),
  });

  const uid = $props.id();
  const compact = $derived(page.stage === 'compact');
  const chapters = $derived(course.units.filter((unit) => unit.kind === 'chapter'));

  let mode = $state<Mode>('paste');
  let syllabus = $state({ paste: '', preset: '' });
  let preset = $state('');
  let defaultMinutes = $state<number | null>(null);
  let series = $state(newSeries());

  const issue = $derived(
    mode === 'series' ? seriesIssue(series.from ?? NaN, series.to ?? NaN) : undefined,
  );
  const read = $derived.by((): SyllabusReading => {
    if (mode !== 'series') {
      const minutes = defaultMinutes !== null && defaultMinutes > 0 ? defaultMinutes : null;
      return parseLectureSyllabus(syllabus[mode], minutes);
    }
    const { from, to, chapter, chapterName, ...rest } = series;
    const lectures = lectureSeries({
      ...rest,
      from: from ?? NaN,
      to: to ?? NaN,
      numbered: (number) => m.course_bulk_numbered({ number }),
    });
    const isAlone = chapter !== NEW_CHAPTER || lectures.length === 0;
    const title = chapterName.trim();
    const above = { kind: 'chapter', title, amount: null, amountUnit: null } as const;
    return { entries: isAlone ? lectures : [above, ...lectures], isCut: false };
  });
  /** What was read, with the reader's corrections over it until what it is read from changes. */
  let drafted = $derived<Listed>({
    items: read.entries.map((entry, key) => ({ ...entry, key })),
    parentId: mode === 'series' && series.chapter !== NEW_CHAPTER ? series.chapter : NO_CHAPTER,
  });
  const batch = new LectureBatch();
  const listed = $derived(batch.rest ?? drafted);
  /** Where the list comes from is not to be changed: something of it is made, or being made. */
  const locked = $derived(batch.adding !== undefined || batch.rest !== undefined);
  const totals = $derived(syllabusTotals(listed.items));
  const tooMany = $derived(issue === 'too_many' || isTooMany(totals) || read.isCut);
  const valid = $derived(
    listed.items.every(
      ({ title, amount }) => title.trim() !== '' && (amount === null || isValidUnitAmount(amount)),
    ),
  );

  /** The list itself was put right, and not only what it is read from. */
  let corrected = $state(false);
  /** Something would be lost by closing: looking at the ways to make a list is nothing yet. */
  const touched = $derived(
    corrected ||
      locked ||
      syllabus.paste !== '' ||
      syllabus.preset !== '' ||
      defaultMinutes !== null ||
      JSON.stringify(series) !== JSON.stringify(newSeries()),
  );
  let form = $state<HTMLElement>();

  const close = (): void => {
    batch.stop();
    open = false;
  };
  const guard = provideCloseGuard(() => open, close);
  guard.hold(() => (open && touched ? 'unsaved' : undefined));
  onDestroy(() => {
    batch.stop();
  });

  function startOver(): void {
    batch.reset();
    [mode, syllabus, preset] = ['paste', { paste: '', preset: '' }, ''];
    [defaultMinutes, series, corrected] = [null, newSeries(), false];
  }

  // Every opening, and every course, starts empty: what was typed was dropped on closing, or
  // is in the course.
  $effect(() => {
    if (open && course.courseId) untrack(startOver);
  });

  /** Takes `items` for what is listed: of the rest of a batch, or of what was read. */
  function correct(items: readonly SyllabusItem[]): void {
    corrected = true;
    if (batch.rest) batch.rest = { ...batch.rest, items };
    else drafted = { ...drafted, items };
  }

  async function add(): Promise<void> {
    if (!course.canEdit || !valid || tooMany) return;
    if (await batch.add(course, listed)) open = false;
  }

  /** The button goes with what is left of the batch: the focus is on where a list begins. */
  async function dropRest(): Promise<void> {
    startOver();
    await tick();
    form?.querySelector<HTMLElement>('textarea')?.focus();
  }
</script>

{#snippet chip(label: string, pressed: boolean, testId: string, onclick: () => void)}
  <button
    type="button"
    aria-pressed={pressed}
    disabled={locked}
    data-testid={testId}
    class={[
      'min-h-8 rounded-full border px-3 text-xs font-medium transition-colors roomy:min-h-touch',
      pressed
        ? 'border-foreground bg-foreground text-background'
        : 'border-border bg-background text-muted-foreground hover:bg-muted',
    ]}
    {onclick}
  >
    {label}
  </button>
{/snippet}

{#snippet syllabusFields(from: 'paste' | 'preset')}
  <div class="grid min-w-0 gap-1.5">
    <Label for="{uid}-syllabus">{m.course_bulk_syllabus()}</Label>
    <Textarea
      id="{uid}-syllabus"
      rows={6}
      class="max-h-60"
      placeholder={m.course_bulk_syllabus_placeholder()}
      aria-describedby="{uid}-syllabus-hint"
      disabled={locked}
      data-testid="bulk-syllabus"
      bind:value={syllabus[from]}
    />
    <p id="{uid}-syllabus-hint" class="text-xs text-muted-foreground">
      {m.course_bulk_syllabus_hint()}
    </p>
  </div>
  <div class="grid min-w-0 gap-1.5">
    <Label for="{uid}-default">{m.course_bulk_default_minutes()}</Label>
    <Input
      id="{uid}-default"
      type="number"
      inputmode="numeric"
      min={UNIT_AMOUNT_MIN}
      max={UNIT_AMOUNT_MAX}
      disabled={locked}
      bind:value={defaultMinutes}
      data-testid="bulk-default-minutes"
      class="tabular-nums sm:max-w-52 roomy:min-h-touch"
    />
  </div>
{/snippet}

{#snippet seriesNumber(field: 'from' | 'to' | 'amount', label: string)}
  <div class="grid min-w-0 gap-1.5">
    <Label for="{uid}-{field}">{label}</Label>
    <Input
      id="{uid}-{field}"
      type="number"
      inputmode="numeric"
      min={field === 'amount' ? UNIT_AMOUNT_MIN : 0}
      disabled={locked}
      bind:value={series[field]}
      aria-invalid={field !== 'amount' && issue ? 'true' : undefined}
      data-testid="bulk-series-{field}"
      class="tabular-nums roomy:min-h-touch"
    />
  </div>
{/snippet}

{#snippet seriesFields()}
  <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
    {@render seriesNumber('from', m.course_bulk_from())}
    {@render seriesNumber('to', m.course_bulk_to())}
  </div>
  {#if issue === 'range'}
    <p class="text-xs text-destructive" role="alert">{m.course_bulk_range_error()}</p>
  {/if}
  <div class="grid min-w-0 gap-1.5">
    <Label for="{uid}-name">{m.course_bulk_name()}</Label>
    <Input
      id="{uid}-name"
      disabled={locked}
      bind:value={series.name}
      aria-describedby="{uid}-name-hint"
      data-testid="bulk-series-name"
      class="roomy:min-h-touch"
    />
    <p id="{uid}-name-hint" class="text-xs text-muted-foreground">{m.course_bulk_name_hint()}</p>
  </div>
  <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
    {@render seriesNumber('amount', m.course_bulk_amount())}
    <div class="grid min-w-0 gap-1.5">
      <Label for="{uid}-unit">{m.course_amount_unit_label()}</Label>
      <select
        id="{uid}-unit"
        class={FIELD}
        disabled={locked}
        bind:value={series.amountUnit}
        data-testid="bulk-series-unit"
      >
        {#each AMOUNT_UNITS as unit (unit)}
          <option value={unit}>{amountUnitLabel(unit)}</option>
        {/each}
      </select>
    </div>
    <div class="grid min-w-0 gap-1.5">
      <Label for="{uid}-chapter">{m.course_bulk_chapter()}</Label>
      <select
        id="{uid}-chapter"
        class={FIELD}
        disabled={locked}
        bind:value={series.chapter}
        data-testid="bulk-series-chapter"
      >
        <option value={NO_CHAPTER}>{m.course_bulk_chapter_none()}</option>
        <option value={NEW_CHAPTER}>{m.course_bulk_chapter_new()}</option>
        {#each chapters as chapter (chapter.id)}
          <option value={chapter.id}>{chapter.title || m.course_chapter_untitled()}</option>
        {/each}
      </select>
    </div>
    {#if series.chapter === NEW_CHAPTER}
      <div class="grid min-w-0 gap-1.5">
        <Label for="{uid}-chapter-name">{m.course_chapter_name()}</Label>
        <Input
          id="{uid}-chapter-name"
          disabled={locked}
          bind:value={series.chapterName}
          data-testid="bulk-series-chapter-name"
          class="roomy:min-h-touch"
        />
      </div>
    {/if}
  </div>
{/snippet}

<Dialog.Root bind:open>
  <Dialog.Content
    data-testid="bulk-lecture-dialog"
    showCloseButton={false}
    onEscapeKeydown={(event: KeyboardEvent) => {
      guard.intercept(event, close);
    }}
    onInteractOutside={(event: Event) => {
      guard.intercept(event, close);
    }}
    class={[
      'flex flex-col gap-0 p-0',
      compact
        ? 'top-0 left-0 h-[calc(100dvh-var(--keyboard))] max-w-none translate-x-0 translate-y-0 rounded-none pt-(--safe-top) pr-(--safe-right) pb-[max(0px,var(--safe-bottom)-var(--keyboard))] pl-(--safe-left) ring-0 sm:max-w-none'
        : 'left-[calc(50%+(var(--safe-left)-var(--safe-right))/2)] max-h-[calc(100dvh-2rem-var(--safe-top)-var(--safe-bottom)-var(--keyboard))] w-[min(32rem,calc(100%-2rem-var(--safe-left)-var(--safe-right)))] max-w-none sm:max-w-none',
    ]}
  >
    <Dialog.Header class="shrink-0 flex-row items-start gap-2 border-b py-2 pr-2 pl-4">
      <div class="min-w-0 flex-1 py-1">
        <Dialog.Title class="flex items-center gap-2 pr-0 text-base font-semibold">
          <ListPlusIcon class="size-4 text-muted-foreground" aria-hidden="true" />
          {m.course_bulk_open()}
        </Dialog.Title>
        <Dialog.Description class="text-xs text-muted-foreground">
          {m.course_bulk_description()}
        </Dialog.Description>
      </div>
      <IconButton
        label={m.ui_close()}
        data-testid="close-bulk-lectures"
        onclick={() => {
          guard.close(close);
        }}
      >
        <XIcon />
      </IconButton>
    </Dialog.Header>

    <div
      bind:this={form}
      class="grid min-h-0 flex-1 content-start gap-4 overflow-y-auto overscroll-contain p-4"
    >
      <div class="flex flex-wrap gap-1.5" role="group" aria-label={m.course_bulk_mode()}>
        {#each MODES as { id, label } (id)}
          {@render chip(label(), mode === id, `bulk-mode-${id}`, () => (mode = id))}
        {/each}
      </div>
      {#if mode === 'series'}
        {@render seriesFields()}
      {:else}
        {#if mode === 'preset'}
          <div class="flex flex-wrap gap-1.5" role="group" aria-label={m.course_bulk_preset()}>
            {#each PRESETS as one (one.id)}
              {@render chip(one.label(), preset === one.id, `bulk-preset-${one.id}`, () => {
                [preset, syllabus.preset] = [one.id, one.syllabus()];
              })}
            {/each}
          </div>
        {/if}
        {@render syllabusFields(mode)}
      {/if}

      <section class="grid gap-3 border-t pt-4" aria-labelledby="{uid}-preview">
        <h3 id="{uid}-preview" class="text-sm font-semibold">{m.course_bulk_preview()}</h3>
        {#if tooMany}
          <p class="text-xs text-destructive" role="alert" data-testid="bulk-too-many">
            {read.isCut
              ? m.course_bulk_cut({
                  max: LECTURE_SYLLABUS_MAX_LINES.toLocaleString(course.workspace.locale),
                })
              : m.course_bulk_too_many({ max: LECTURE_BATCH_MAX, chapters: CHAPTER_BATCH_MAX })}
          </p>
        {:else if listed.items.length === 0}
          <p class="text-xs text-muted-foreground">{m.course_bulk_preview_empty()}</p>
        {:else}
          <p class="text-xs font-medium tabular-nums" role="status" data-testid="bulk-totals">
            {m.course_bulk_totals({ ...totals, time: minutesText(totals.minutes) })}
          </p>
          <BulkLecturePreview
            items={listed.items}
            disabled={batch.adding !== undefined}
            onChange={(next: SyllabusItem) => {
              correct(listed.items.map((item) => (item.key === next.key ? next : item)));
            }}
            onRemove={(key: number) => {
              correct(listed.items.filter((item) => item.key !== key));
            }}
          />
        {/if}
      </section>
    </div>

    <div class="flex shrink-0 flex-wrap items-center justify-between gap-2 border-t px-4 py-3">
      <p class="min-w-0 flex-1 text-xs" role="status" data-testid="bulk-status">
        {#if batch.adding}
          {m.course_bulk_progress(batch.adding)}
        {:else if batch.partial}
          <span class="text-destructive">{m.course_bulk_partial(batch.partial)}</span>
        {:else if !valid}
          <span class="text-destructive">
            {m.course_bulk_invalid({ min: UNIT_AMOUNT_MIN, max: UNIT_AMOUNT_MAX })}
          </span>
        {/if}
      </p>
      {#if batch.adding}
        <Button
          type="button"
          variant="outline"
          class="roomy:min-h-touch"
          data-testid="bulk-stop"
          onclick={() => {
            batch.stop();
          }}
        >
          {m.course_bulk_stop()}
        </Button>
      {:else}
        {#if batch.rest}
          <Button
            type="button"
            variant="outline"
            class="roomy:min-h-touch"
            data-testid="bulk-start-over"
            onclick={() => void dropRest()}
          >
            {m.course_bulk_start_over()}
          </Button>
        {/if}
        <Button
          type="button"
          class="roomy:min-h-touch"
          disabled={listed.items.length === 0 || tooMany || !valid}
          data-testid="bulk-submit"
          onclick={() => void add()}
        >
          {m.course_bulk_submit({ count: listed.items.length })}
        </Button>
      {/if}
    </div>
  </Dialog.Content>
</Dialog.Root>

<CloseGuardDialog {guard} />
