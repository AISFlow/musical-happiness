<!--
  The plan of the day: today's cards, units, reviews, meetings and routines of
  the workspace put into blocks of time between 06:00 and 23:00, in the morning,
  the afternoon and the evening. A thing is added at the next free time, now or
  later (a meeting at its own), and its time, its length and its place among
  the others are changed on its row. Two that share time are said to. A change the
  browser does not keep is not made, and that is said.

  The plan is the reader's own and stays in this browser (`day-plan.svelte.ts`).
-->
<script lang="ts">
  import './day-planner.css';

  import { tick } from 'svelte';
  import PlusIcon from '@lucide/svelte/icons/plus';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { displayTime } from '$lib/logic/format.ts';
  import { wallClockTime } from '$lib/logic/time.ts';
  import { minuteOfDay, type PlanItem } from '$lib/logic/today-plan-items.ts';
  import {
    blockKey,
    changeBlock,
    DAY_END_MIN,
    DAY_PARTS,
    DAY_START_MIN,
    dayPartOf,
    dayTotals,
    endOf,
    freeStart,
    MAX_BLOCKS,
    overlapsOf,
    removeBlock,
    STEP_MIN,
    swapBlock,
    type DayPart,
    type TimeBlock,
  } from '$lib/logic/today-time-blocks.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { putIn, type DayPlan, type PlanChange } from './day-plan.svelte.ts';
  import { itemTitle, kindName, minutesText, partName, SELECT_CLASS } from './plan-text.ts';
  import PlanBlockRow, { type PlanControl } from './PlanBlockRow.svelte';
  import type { TodayItems } from './today-items.svelte.ts';

  interface Props {
    workspace: Workspace;
    plan: DayPlan;
    items: TodayItems;
    onFocus: (item: PlanItem) => void;
  }

  let { workspace, plan, items, onFocus }: Props = $props();

  const CLOCK_MS = 30_000;

  const uid = $props.id();
  let root = $state<HTMLElement>();
  let now = $state(Date.now());
  /** Where the next thing added goes: the next free time, or one of a part of the day. */
  let into = $state<DayPart | 'next'>('next');
  const nothingOf = (_plan: DayPlan): string => '';
  /** What the last change of the plan shown came to, for a screen reader. */
  let said = $derived(nothingOf(plan));
  /** The plan whose last change the browser did not keep. */
  let refused = $state.raw<DayPlan>();

  $effect(() => {
    const clock = setInterval(() => {
      now = Date.now();
    }, CLOCK_MS);
    return () => {
      clearInterval(clock);
    };
  });

  const { timeZone, hourCycle } = $derived(workspace.regional);
  const nowMin = $derived(minuteOfDay(now, timeZone));
  const totals = $derived(dayTotals(plan.blocks, nowMin));
  const overlaps = $derived(overlapsOf(plan.blocks));
  const planned = $derived(new Set(plan.blocks.map(blockKey)));
  const waiting = $derived(items.list.filter((item) => !item.done && !planned.has(item.key)));
  /** All there is to plan is known, but for routines that could not be read, which is said. */
  const known = $derived(
    ['yes', 'partial'].includes(items.listed('card')) && items.listed('routine') !== 'loading',
  );
  const full = $derived(plan.blocks.length >= MAX_BLOCKS);

  const timeText = (minutes: number): string =>
    displayTime(wallClockTime(plan.place.date, Math.floor(minutes / 60), minutes % 60, timeZone), {
      locale: workspace.locale,
      timeZone,
      hourCycle,
    });
  const starts = $derived(
    Array.from({ length: (DAY_END_MIN - DAY_START_MIN) / STEP_MIN }, (_, step) => {
      const value = DAY_START_MIN + step * STEP_MIN;
      return { value, label: timeText(value) };
    }),
  );
  const parts = $derived(
    DAY_PARTS.map(({ part, from, to }) => {
      const blocks = plan.blocks.filter((block) => dayPartOf(block.startMin) === part);
      return {
        part,
        blocks,
        hours: m.today_plan_hours({ from: timeText(from), to: timeText(to) }),
        minutes: blocks.reduce((sum, block) => sum + block.durationMin, 0),
      };
    }),
  );

  /** Where `item` goes among `blocks` when it is added; undefined where nothing that long is free. */
  function startFor(
    item: PlanItem,
    blocks: readonly TimeBlock[],
    wanted = into,
  ): number | undefined {
    if (wanted === 'next' && item.startMin !== undefined) return item.startMin;
    const part = DAY_PARTS.find((one) => one.part === wanted);
    const from = Math.max(nowMin, part?.from ?? DAY_START_MIN);
    return freeStart(blocks, item.durationMin, from, part?.to);
  }

  /** What a block is of; no more than its kind until today's list says whether it is still on it. */
  function titleOf(key: string): string {
    const item = items.of(key);
    if (item) return itemTitle(item);
    const block = plan.blocks.find((one) => blockKey(one) === key);
    if (!block || items.listed(block.kind) === 'yes') return m.today_plan_gone();
    return kindName(block.kind);
  }

  function aboutOf(block: TimeBlock): string {
    const place = items.of(blockKey(block))?.place;
    if (place) return `${kindName(block.kind)} · ${place}`;
    return items.listed(block.kind) === 'loading' ? m.app_loading() : kindName(block.kind);
  }

  /**
   * Makes a change in its turn among the tabs. Undefined where the plan shown by then is of
   * another day or workspace: nothing is said there of this one, and no focus is moved.
   */
  async function make(
    change: (blocks: readonly TimeBlock[]) => readonly TimeBlock[],
  ): Promise<PlanChange | undefined> {
    const at = plan;
    // Taken away first: the same words said again are heard again.
    [said, refused] = ['', undefined];
    const came = await at.changeInTurn(change);
    if (plan !== at) return undefined;
    if (came === 'refused') refused = at;
    return came;
  }

  /** Puts the focus on `control`, but for a reader who has gone on from `from` meanwhile. */
  function refocus(from: Element | null, control: HTMLElement | null | undefined): void {
    const at = document.activeElement;
    if (!at || at === from || at === document.body) control?.focus();
  }

  async function add(item: PlanItem): Promise<void> {
    const title = itemTitle(item);
    // The part picked as it was pressed: another may be picked for the next one meanwhile.
    const wanted = into;
    const came = await make(putIn(item, (blocks) => startFor(item, blocks, wanted)));
    const startMin = plan.startOf(item);
    if (came === 'kept' && startMin !== undefined)
      said = m.today_plan_added({ title, time: timeText(startMin) });
    else if (came === 'same') said = m.today_plan_no_room({ title });
  }

  /**
   * Changes the plan at a control of a block's row, and leaves the focus on it: the row may
   * have gone to another place, or to another part of the day, where it is drawn anew. Whether
   * the plan has the change.
   */
  async function edit(
    key: string,
    control: PlanControl,
    change: (blocks: readonly TimeBlock[]) => readonly TimeBlock[],
  ): Promise<boolean> {
    const from = document.activeElement;
    const came = await make(change);
    if (!came) return false;
    const title = titleOf(key);
    const block = plan.blocks.find((one) => blockKey(one) === key);
    if (came === 'same') said = m.today_plan_stays({ title });
    else if (came === 'kept' && block)
      said = m.today_plan_moved({ title, time: timeText(block.startMin) });
    await tick();
    const row = Array.from(root?.querySelectorAll<HTMLElement>('[data-plan-key]') ?? []).find(
      (one) => one.dataset.planKey === key,
    );
    refocus(from, row?.querySelector<HTMLElement>(`[data-control="${control}"]`));
    return came === 'kept';
  }

  async function remove(key: string): Promise<void> {
    const [title, from] = [titleOf(key), document.activeElement];
    if ((await make((blocks) => removeBlock(blocks, key))) !== 'kept') return;
    said = m.today_plan_removed({ title });
    await tick();
    refocus(from, root?.querySelector<HTMLElement>('h3'));
  }

  /** Moves a block that shares time with another to the next time it has to itself. */
  function settle(key: string): void {
    void edit(key, 'start', (blocks) => {
      // As it is by then: another tab may have made it longer.
      const block = blocks.find((one) => blockKey(one) === key);
      if (!block) return blocks;
      const startMin = freeStart(removeBlock(blocks, key), block.durationMin, block.startMin);
      return startMin === undefined ? blocks : changeBlock(blocks, key, { startMin });
    });
  }
</script>

<section class="day-plan" aria-labelledby="{uid}-title" bind:this={root} data-testid="day-planner">
  <header class="day-plan-head">
    <h3 id="{uid}-title" class="text-sm font-medium outline-none" tabindex="-1">
      {m.today_plan_title()}
    </h3>
    <p class="text-xs text-muted-foreground tabular-nums" data-testid="plan-totals">
      {m.today_plan_totals({
        planned: minutesText(totals.plannedMin),
        left: minutesText(totals.remainingMin),
      })}
    </p>
  </header>
  {#if totals.overMin > 0}
    <p class="text-xs text-destructive" data-testid="plan-over">
      {m.today_plan_over({ over: minutesText(totals.overMin) })}
    </p>
  {/if}
  {#if refused === plan}
    <p class="text-xs text-destructive" role="alert" data-testid="plan-refused">
      {m.today_plan_not_saved()}
    </p>
  {/if}
  <p class="sr-only" role="status" data-testid="plan-said">{said}</p>

  <div class="day-plan-body">
    <div class="day-plan-parts">
      {#each parts as { part, blocks, hours, minutes } (part)}
        <section class="day-plan-part" aria-labelledby="{uid}-{part}" data-testid="plan-{part}">
          <h4 id="{uid}-{part}" class="flex flex-wrap items-baseline gap-2 text-sm font-medium">
            {partName(part)}
            <span class="text-xs text-muted-foreground tabular-nums">
              {hours}{minutes > 0 ? ` · ${minutesText(minutes)}` : ''}
            </span>
          </h4>
          {#if blocks.length > 0}
            <ol class="day-plan-list">
              {#each blocks as block (blockKey(block))}
                {@const key = blockKey(block)}
                {@const item = items.of(key)}
                {@const listed = items.listed(block.kind)}
                {@const over = overlaps.get(key)}
                <PlanBlockRow
                  {block}
                  title={titleOf(key)}
                  about={aboutOf(block)}
                  done={!items.isOpen(key) &&
                    (listed === 'yes' || (listed === 'partial' && item !== undefined))}
                  now={block.startMin <= nowMin && nowMin < endOf(block)}
                  overlap={over
                    ? m.today_plan_overlaps({
                        titles: over.map((one) => titleOf(blockKey(one))).join(', '),
                      })
                    : undefined}
                  first={swapBlock(plan.blocks, key, -1) === plan.blocks}
                  last={swapBlock(plan.blocks, key, 1) === plan.blocks}
                  {starts}
                  {timeText}
                  onChange={(control: PlanControl, change: Partial<TimeBlock>) =>
                    edit(key, control, (all) => changeBlock(all, key, change))}
                  onSwap={(control: PlanControl, direction: -1 | 1) =>
                    void edit(key, control, (all) => swapBlock(all, key, direction))}
                  onSettle={() => {
                    settle(key);
                  }}
                  onRemove={() => void remove(key)}
                  onFocus={item
                    ? () => {
                        onFocus(item);
                      }
                    : undefined}
                />
              {/each}
            </ol>
          {:else}
            <p class="text-xs text-muted-foreground">{m.today_plan_part_empty()}</p>
          {/if}
        </section>
      {/each}
    </div>

    <section class="day-plan-waiting" aria-labelledby="{uid}-waiting" data-testid="plan-waiting">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <h4 id="{uid}-waiting" class="text-sm font-medium">
          {m.today_plan_waiting({ count: known ? waiting.length : '…' })}
        </h4>
        <label class="flex items-center gap-2 text-xs text-muted-foreground">
          {m.today_plan_into()}
          <select class={SELECT_CLASS} bind:value={into} data-testid="plan-into">
            <option value="next">{m.today_plan_into_next()}</option>
            {#each DAY_PARTS as { part } (part)}
              <option value={part}>{partName(part)}</option>
            {/each}
          </select>
        </label>
      </div>
      {#if items.routinesFailed}
        <p class="text-xs text-destructive" data-testid="plan-routines-failed">
          {m.today_plan_routines_failed()}
        </p>
      {/if}
      {#if waiting.length > 0}
        <ul class="day-plan-list day-plan-choices">
          {#each waiting as item (item.key)}
            {@const title = itemTitle(item)}
            {@const room = !full && startFor(item, plan.blocks) !== undefined}
            <li class="flex items-center gap-2 rounded-md border py-1 pr-1 pl-3">
              <span class="min-w-0 flex-1">
                <span class="block truncate text-sm" {title}>{title}</span>
                <span class="block truncate text-xs text-muted-foreground">
                  {kindName(item.kind)}{item.place ? ` · ${item.place}` : ''}
                </span>
              </span>
              <Button
                variant="ghost"
                size="sm"
                class="shrink-0 roomy:min-h-touch"
                disabled={!room}
                title={room ? undefined : m.today_plan_no_room({ title })}
                aria-label={m.today_plan_add({ title })}
                data-testid="plan-add"
                onclick={() => void add(item)}
              >
                <PlusIcon class="size-4" aria-hidden="true" />
                {minutesText(item.durationMin)}
              </Button>
            </li>
          {/each}
        </ul>
      {:else if known}
        <p class="text-xs text-muted-foreground">{m.today_plan_waiting_none()}</p>
      {:else if items.listed('card') === 'failed'}
        <p class="text-xs text-destructive" role="alert" data-testid="plan-unread">
          {m.today_plan_unread()}
        </p>
      {:else}
        <p class="text-xs text-muted-foreground" role="status">{m.app_loading()}</p>
      {/if}
    </section>
  </div>
</section>
