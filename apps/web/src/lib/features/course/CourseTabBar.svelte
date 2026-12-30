<!--
  Horizontal WAI-ARIA tab strip for switching a course between Units, Schedule,
  Study Meetings, and Exams. A tab with nothing in it is left out unless it is
  the one shown: the course menu makes the first meeting or exam, and the
  schedule panel opens a schedule that is still empty. Supports
  keyboard ArrowLeft/ArrowRight/Home/End navigation and compact wrapping on
  390px screens. Never mounted on public share links (`/shared/...`).
-->
<script lang="ts">
  import BookOpenIcon from '@lucide/svelte/icons/book-open';
  import CalendarClockIcon from '@lucide/svelte/icons/calendar-clock';
  import ClipboardCheckIcon from '@lucide/svelte/icons/clipboard-check';
  import UsersIcon from '@lucide/svelte/icons/users';

  import { m } from '$lib/i18n/paraglide/messages.js';

  import {
    courseExamsTabChunk,
    courseMeetingsTabChunk,
    courseScheduleTabChunk,
  } from './course-chunks.ts';
  import type { CourseSectionTab } from './course-meeting-labels.ts';

  interface Props {
    active: CourseSectionTab;
    /** There is a schedule to show, though no unit may have a day yet. */
    hasSchedule: boolean;
    /** How many units have a day. */
    scheduledUnitCount: number;
    meetingsCount: number;
    examsCount: number;
    panelIdPrefix: string;
    onSelect: (tab: CourseSectionTab) => void;
  }

  let {
    active,
    hasSchedule,
    scheduledUnitCount,
    meetingsCount,
    examsCount,
    panelIdPrefix,
    onSelect,
  }: Props = $props();

  let listElement = $state<HTMLElement>();

  const all = $derived([
    {
      id: 'units' as const,
      label: m.course_tab_units(),
      isHeld: true,
      count: 0,
      icon: BookOpenIcon,
    },
    {
      id: 'schedule' as const,
      label: m.course_tab_schedule(),
      isHeld: hasSchedule,
      count: scheduledUnitCount,
      icon: CalendarClockIcon,
    },
    {
      id: 'meetings' as const,
      label: m.course_tab_meetings(),
      isHeld: meetingsCount > 0,
      count: meetingsCount,
      icon: UsersIcon,
    },
    {
      id: 'exams' as const,
      label: m.course_tab_exams(),
      isHeld: examsCount > 0,
      count: examsCount,
      icon: ClipboardCheckIcon,
    },
  ]);
  const tabs = $derived(all.filter((tab) => tab.isHeld || tab.id === active));
  const order = $derived(tabs.map((tab) => tab.id));

  // A phone has no room for every tab: the one shown is brought to where it is seen, again
  // as the tabs before it come and go.
  $effect(() => {
    const at = tabs.findIndex((one) => one.id === active);
    const tab = listElement?.querySelectorAll<HTMLElement>('[role="tab"]')[at];
    if (!listElement || !tab) return;
    const [start, room] = [tab.offsetLeft - listElement.offsetLeft, listElement.clientWidth];
    const beyond = start + tab.offsetWidth - room;
    if (listElement.scrollLeft > start) listElement.scrollLeft = start;
    else if (listElement.scrollLeft < beyond) listElement.scrollLeft = beyond;
  });

  function warmTab(id: CourseSectionTab): void {
    if (id === 'schedule') courseScheduleTabChunk.prefetch();
    else if (id === 'meetings') courseMeetingsTabChunk.prefetch();
    else if (id === 'exams') courseExamsTabChunk.prefetch();
  }

  function focusAndSelect(next: CourseSectionTab): void {
    onSelect(next);
    const button = listElement?.querySelector<HTMLButtonElement>(`[data-tab="${next}"]`);
    button?.focus();
  }

  function onkeydown(event: KeyboardEvent): void {
    const index = order.indexOf(active);
    if (index === -1) return;
    const moves: Partial<Record<string, number>> = {
      ArrowRight: (index + 1) % order.length,
      ArrowLeft: (index - 1 + order.length) % order.length,
      Home: 0,
      End: order.length - 1,
    };
    const at = moves[event.key];
    const next = at === undefined ? undefined : order[at];
    if (!next) return;
    event.preventDefault();
    focusAndSelect(next);
  }
</script>

<div
  bind:this={listElement}
  role="tablist"
  aria-label={m.course_tabs_label()}
  data-testid="course-tabs"
  class="flex min-w-0 items-center gap-1 overflow-x-auto"
>
  {#each tabs as tab (tab.id)}
    {@const selected = active === tab.id}
    {@const Icon = tab.icon}
    <button
      type="button"
      role="tab"
      id="{panelIdPrefix}-tab-{tab.id}"
      aria-selected={selected}
      aria-controls={selected ? `${panelIdPrefix}-panel-${tab.id}` : undefined}
      tabindex={selected ? 0 : -1}
      data-tab={tab.id}
      data-testid="course-tab-{tab.id}"
      class={[
        'inline-flex shrink-0 items-center gap-1.5 rounded-md px-2.5 py-1.5 text-sm font-medium transition-colors roomy:min-h-touch',
        selected
          ? 'border border-border bg-accent text-accent-foreground'
          : 'border border-transparent text-muted-foreground hover:bg-muted hover:text-foreground',
      ]}
      onpointerenter={() => {
        warmTab(tab.id);
      }}
      onfocus={() => {
        warmTab(tab.id);
      }}
      onclick={() => {
        onSelect(tab.id);
      }}
      {onkeydown}
    >
      <Icon class="size-4 shrink-0" aria-hidden="true" />
      <span>{tab.label}</span>
      {#if tab.count > 0}
        <span
          class="rounded-full bg-muted px-1.5 text-xs text-muted-foreground tabular-nums"
          data-testid="course-tab-{tab.id}-count"
        >
          {tab.count}
        </span>
      {/if}
    </button>
  {/each}
</div>
