<!--
  Calendar view: places cards by one date property across Month, Week (bars /
  agenda), Week Time-Grid (7-day wide / 3-day narrow), and Day Time-Grid
  (1-day) modes. Period and selected day live above the rendered layout so
  viewport resizes preserve state; scale is persisted per view on this device.
-->
<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { on } from 'svelte/events';

  import { faceProperties } from '$lib/components/card-face/face.ts';
  import BottomSheet from '$lib/components/sheet/BottomSheet.svelte';
  import { focusAdrift } from '$lib/focus.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { overlayPresentation } from '$lib/layout/presentation.ts';
  import { fingerPointer, page, PaneRoom } from '$lib/layout/room.svelte.ts';
  import { datesWritable, displayProperty, weekOf, type BarGrip } from '$lib/logic/calendar.ts';
  import { addDays, type CalendarDate, type DateValue } from '$lib/logic/dates.ts';
  import type { Days } from '$lib/logic/dependencies.ts';
  import type { Card, PropertyTemplate } from '$lib/logic/wire.ts';
  import { DeviceToday } from '$lib/state/device-today.svelte.ts';
  import { registerNewCard } from '$lib/state/new-card.ts';

  import type { ViewProps } from '../props.ts';

  import DayList from './DayList.svelte';
  import DayOverlay from './DayOverlay.svelte';
  import DayPicker from './DayPicker.svelte';
  import DragChip from './DragChip.svelte';
  import MiniMonth from './MiniMonth.svelte';
  import MonthGrid from './MonthGrid.svelte';
  import TimeGrid from './TimeGrid.svelte';
  import Toolbar from './Toolbar.svelte';
  import Undated from './Undated.svelte';
  import WeekAgenda from './WeekAgenda.svelte';
  import { CardDrag } from './card-drag.svelte.ts';
  import { MinuteClock } from './clock.svelte.ts';
  import { DateChange } from './date-change.svelte.ts';
  import { CardMaker } from './making.svelte.ts';
  import { periodTitle, shownDays } from './period-title.ts';
  import { isTimeGrid, Period, type Scale } from './period.svelte.ts';
  import { Placed } from './placed.ts';
  import { scheduleOf } from './schedule.ts';
  import { TimeGridDrag } from './time-grid-drag.svelte.ts';
  import { buildTimeGridLayout } from './time-grid-layout.ts';
  import { UndatedColumn } from './undated-column.svelte.ts';
  import { moveCardTime, moveCardToAllDay, resizeCardTime, writeDays } from './write.ts';

  let { board, view, cards, cardHref, onOpenCard }: ViewProps = $props();

  const locale = $derived(board.workspace.locale);
  const regional = $derived(board.workspace.regional);
  const templates = $derived(board.board?.cardProperties ?? []);
  const template = $derived(displayProperty(view.fields.dateProperty, templates));
  const clock = new MinuteClock();
  const deviceToday = new DeviceToday(() => regional.timeZone);
  const today = $derived(deviceToday.date);

  const period = new Period(
    untrack(() => view.id),
    untrack(() => today),
    untrack(() => board.workspace.me?.id),
  );
  const month = $derived(period.month);
  const selected = $derived(period.selected);
  const scale = $derived(period.scale);
  const timeGrid = $derived(isTimeGrid(scale));

  const box = new PaneRoom();
  const bars = $derived(box.columns);
  const narrow = $derived(!bars);
  const sheet = $derived(overlayPresentation(page.stage) === 'sheet');
  let dayOpen = $derived<boolean>(bars && false);

  const undated = new UndatedColumn({
    sheet: () => sheet,
    onOpenCard: (cardId: string) => {
      onOpenCard(cardId);
    },
    onopen: () => {
      dayOpen = false;
    },
  });

  /** The week in view by its first day: another day picked in it draws nothing again. */
  const weekFirst = $derived(weekOf(selected, regional.weekStart)[0] ?? selected);
  const weeks = $derived(
    scale === 'week' || (scale === 'week-time' && !narrow)
      ? [weekOf(weekFirst, regional.weekStart)]
      : period.weeks(regional.weekStart, narrow),
  );
  const visibleDays = $derived(weeks[0] ?? [selected]);
  const shown = $derived(shownDays(scale, weeks, month));
  const placed = $derived(new Placed(cards, template, regional, locale, weeks.flat()));
  const timeLayout = $derived(
    timeGrid
      ? buildTimeGridLayout(cards, placed.spans, template, visibleDays, regional.timeZone)
      : undefined,
  );

  const finger = $derived(fingerPointer.current);
  let body: HTMLElement | undefined;

  function attachBody(element: HTMLElement): () => void {
    body = element;
    return on(element, 'focusin', () => {
      undated.left();
    });
  }

  function focusDay(): void {
    body
      ?.querySelector<HTMLElement>(
        `[data-day="${selected}"][data-day-button], [data-day="${selected}"] [data-day-button]`,
      )
      ?.focus();
  }

  function select(date: CalendarDate): void {
    period.select(date);
  }

  function setScale(next: Scale): void {
    dayOpen = false;
    period.scale = next;
  }

  function step(by: number): void {
    dayOpen = false;
    period.step(by, today, narrow);
  }

  function goToday(): void {
    dayOpen = false;
    period.goTo(today);
  }

  function pick(date: CalendarDate): void {
    selectOnly(date);
    if (bars && !timeGrid) dayOpen = true;
  }

  function selectOnly(date: CalendarDate): void {
    undated.open = false;
    select(date);
  }

  function move(by: number): void {
    select(addDays(selected, by));
    void tick().then(focusDay);
  }

  const dateChange = new DateChange({
    body: () => body,
    onopen: () => {
      dayOpen = false;
      undated.open = false;
    },
    select,
    focusDay,
    focusUndated: () => undated.button?.focus(),
  });

  const writable = $derived(datesWritable(template));
  const creatable = $derived(writable && board.canEdit);
  const rows = $derived({
    placed,
    templates,
    shownProperties: view.fields.shownProperties,
    users: board.workspace.users,
    cardHref,
    board,
    onChangeDate: writable ? dateChange.start : undefined,
  });
  const fixed = $derived(
    writable
      ? undefined
      : m.calendar_dates_fixed({
          property: template?.name ?? m['PropertyType.CreatedTime'](),
        }),
  );
  const lists = $derived({ ...rows, today, fixed });

  let writing = $state(0);

  /** Writes a card's date as a drag left it, unless the property the drag began on has changed. */
  async function write(
    cardId: string,
    templateId: string | undefined,
    send: (...to: [typeof board, Card, PropertyTemplate]) => Promise<boolean>,
    settlesFocus = true,
  ): Promise<void> {
    const card = placed.card(cardId);
    if (!board.canEdit || !card || !template || !writable) return;
    if (templateId !== undefined && template.id !== templateId) return;
    writing += 1;
    void send(board, card, template).finally(() => {
      writing -= 1;
    });
    if (!settlesFocus) return;
    await tick();
    if (focusAdrift(undated.button)) undated.button?.focus();
  }

  const zone = (): string => regional.timeZone;
  const dropCard = (id: string, grip: BarGrip, days: Days, property?: string): void =>
    void write(id, property, (...to) => writeDays(...to, grip, days, zone()));

  const drag = new CardDrag({
    days: (cardId: string) => placed.span(cardId),
    enabled: () => creatable && !timeGrid,
    ondrop: dropCard,
  });

  const createOn = (date: CalendarDate, value?: DateValue, property?: string): void =>
    void maker.on(date, value, property);

  const timeDrag = new TimeGridDrag({
    enabled: () => creatable && timeGrid,
    templateId: () => (writable ? template?.id : undefined),
    timeZone: zone,
    block: (id, date) => timeLayout?.byDay.get(date)?.find((item) => item.id === id),
    days: (id) => placed.span(id),
    onMoveTime: (id, day, start, property) =>
      void write(id, property, (...to) => moveCardTime(...to, day, start, zone())),
    onResizeTime: (id, day, end, property) =>
      void write(id, property, (...to) => resizeCardTime(...to, day, end, zone()), false),
    onConvertToAllDay: (id, day, property) =>
      void write(id, property, (...to) => moveCardToAllDay(...to, day, zone())),
    onCreateRange: createOn,
    onDropAllDay: dropCard,
  });

  // A drag begun under another property than the one that places the cards now ends.
  const templateId = $derived(template?.id);
  $effect(() => {
    if (templateId === undefined) return;
    return () => {
      timeDrag.cancel();
    };
  });

  const maker = new CardMaker(() => ({ board, view, templates, template }), {
    select,
    focusDay,
    onOpenCard: (cardId: string) => {
      onOpenCard(cardId);
    },
  });
  $effect(() => {
    if (!creatable) return;
    return registerNewCard(view.id, () => maker.on(period.selected));
  });
</script>

<div
  data-testid="calendar"
  data-settling={writing > 0 ? '' : undefined}
  data-month="{month.year}-{String(month.month).padStart(2, '0')}"
  data-selected={selected}
  data-scale={scale}
  data-layout={box.measured ? (bars ? 'bars' : 'mini') : undefined}
  class="flex h-full min-h-0 flex-col"
>
  <Toolbar
    title={periodTitle(scale, weeks, month, locale, today)}
    {scale}
    {narrow}
    onscale={setScale}
    onstep={step}
    ontoday={goToday}
    {today}
    {shown}
    {locale}
    schedule={() => scheduleOf(board, view, placed, shown, today)}
    undated={placed.undated.length}
    undatedOpen={undated.open}
    bind:undatedButton={undated.button}
    onundated={() => void undated.toggle()}
  />

  <div
    class="relative flex min-h-0 flex-1 flex-col"
    {@attach box.attach}
    {@attach drag.attach}
    {@attach timeDrag.attach}
  >
    <div
      class={['relative flex min-h-0 flex-1 flex-col', !bars && !timeGrid && 'overflow-y-auto']}
      {@attach attachBody}
    >
      {#if !box.measured}
        <!-- Measured first: what is drawn depends on the width. -->
      {:else if timeGrid && timeLayout}
        <TimeGrid
          days={visibleDays}
          {scale}
          {narrow}
          {placed}
          layout={timeLayout}
          {today}
          {selected}
          nowMs={clock.now}
          {finger}
          editable={creatable}
          {board}
          {fixed}
          {cardHref}
          {onOpenCard}
          onselect={selectOnly}
          onmoveDay={move}
          onscale={setScale}
          onCreateAllDay={creatable ? createOn : undefined}
          onCreateTime={creatable ? createOn : undefined}
          onChangeDate={creatable ? dateChange.start : undefined}
          preview={timeDrag.preview}
          allDayPreview={timeDrag.allDayPreview}
        />
      {:else if bars}
        <MonthGrid
          {weeks}
          week={scale === 'week'}
          shownOf={(card: Card) => faceProperties(card, templates, view.fields.shownProperties)}
          {placed}
          {month}
          {today}
          {selected}
          {finger}
          {cardHref}
          {onOpenCard}
          onpick={pick}
          onmove={move}
          oncreate={creatable ? createOn : undefined}
          draggable={creatable}
          dragging={drag.preview}
        />
      {:else if scale === 'week'}
        <div
          class={[
            'flex min-h-0 flex-1 flex-col',
            board.canEdit && 'pb-[calc(var(--safe-bottom)+5rem)]',
          ]}
        >
          <WeekAgenda
            week={weeks[0] ?? []}
            {placed}
            {today}
            {selected}
            rows={{ ...rows, onOpenCard }}
            {fixed}
            onpick={pick}
            onmove={move}
            oncreate={creatable ? createOn : undefined}
          />
        </div>
      {:else}
        <MiniMonth {weeks} {placed} {month} {today} {selected} onpick={pick} onmove={move} />
        <div
          class={[
            'box-content flex min-h-36 flex-1 flex-col border-t',
            board.canEdit ? 'pb-[calc(var(--safe-bottom)+5rem)]' : 'pb-(--safe-bottom)',
          ]}
        >
          <DayList
            date={selected}
            {...lists}
            {onOpenCard}
            oncreate={creatable ? createOn : undefined}
          />
        </div>
      {/if}
    </div>

    {#if undated.open && !sheet}
      <div
        data-testid="undated-panel"
        class={[
          'absolute inset-y-0 right-0 z-30 flex w-80 max-w-full flex-col border-l bg-background pb-(--safe-bottom) shadow-lg',
          (drag.preview ?? timeDrag.preview ?? timeDrag.allDayPreview ?? timeDrag.active) &&
            'pointer-events-none opacity-30',
        ]}
        {@attach undated.attach}
      >
        <Undated
          {...rows}
          onOpenCard={(cardId: string) => void undated.openCard(cardId)}
          onclose={undated.close}
        />
      </div>
    {/if}
  </div>
</div>

<DayPicker
  bind:cardId={dateChange.cardId}
  bind:open={dateChange.open}
  line={dateChange.line}
  {board}
  {placed}
  {template}
  {selected}
  {today}
  {sheet}
  onmoved={(date: CalendarDate) => void dateChange.moved(date)}
  onclosed={(dated: boolean) => void dateChange.closed(dated)}
/>

{#if sheet}
  <BottomSheet
    bind:open={undated.open}
    returnFocus={() => undated.button}
    title={m.calendar_undated_count({ count: placed.undated.length })}
  >
    <Undated {...rows} onOpenCard={(cardId: string) => void undated.openCard(cardId)} />
  </BottomSheet>
{/if}

<DragChip preview={drag.preview} at={drag.at} {placed} />

{#if bars && !timeGrid}
  <DayOverlay
    bind:open={dayOpen}
    {sheet}
    {finger}
    {selected}
    {locale}
    {lists}
    mayFocusDay={() => !undated.open}
    {focusDay}
    {onOpenCard}
    oncreate={creatable ? createOn : undefined}
  />
{/if}
