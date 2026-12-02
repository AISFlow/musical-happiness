<!--
  Bottom lesson navigation bar for an open course unit:
  `[← Previous unit] · [Mark complete / Completed] · [Next unit →]`
  computed in flattened depth-first course outline order (`adjacentUnits`).
  Respects touch target sizing (`roomy:min-h-touch`) and mobile Safe-Area /
  virtual-keyboard bottom insets.
-->
<script lang="ts">
  import ArrowLeftIcon from '@lucide/svelte/icons/arrow-left';
  import ArrowRightIcon from '@lucide/svelte/icons/arrow-right';
  import CircleIcon from '@lucide/svelte/icons/circle';
  import CircleCheckIcon from '@lucide/svelte/icons/circle-check';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { adjacentUnits } from '$lib/logic/page-tree.ts';
  import type { CourseStore } from '$lib/state/index.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    course: CourseStore;
    unitId: string;
    unitHref?: ((unitId: string) => string) | undefined;
    onOpenUnit?: ((unitId: string) => void) | undefined;
  }

  let { course, unitId, unitHref, onOpenUnit }: Props = $props();

  const { previous, next } = $derived(adjacentUnits(course.units, unitId));
  const canTrack = $derived(course.canTrackProgress);
  const completed = $derived(course.progress.isCompleted(unitId));
  const busy = $derived(course.progress.isBusy(unitId));
  const shown = $derived(previous !== undefined || next !== undefined || canTrack);

  function unitLabel(title: string): string {
    return title || m.course_unit_untitled();
  }

  function handleNavigate(event: MouseEvent, targetId: string): void {
    if (!onOpenUnit) return;
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }
    event.preventDefault();
    onOpenUnit(targetId);
  }
</script>

{#if shown}
  <nav
    aria-label={m.course_unit_lesson_nav()}
    data-testid="unit-lesson-footer"
    data-print-hide
    class="mt-2 flex flex-wrap items-center justify-between gap-2 border-t pt-4 pb-[calc(var(--safe-bottom)+var(--keyboard))]"
  >
    {#if previous}
      {@const prevTitle = unitLabel(previous.title)}
      <Button
        variant="outline"
        size="sm"
        href={unitHref ? unitHref(previous.id) : undefined}
        aria-label={m.course_unit_previous_to({ title: prevTitle })}
        title={prevTitle}
        data-testid="unit-lesson-prev"
        class="max-w-full min-w-0 gap-1.5 roomy:min-h-touch"
        onclick={(event: MouseEvent) => {
          handleNavigate(event, previous.id);
        }}
      >
        <ArrowLeftIcon class="size-4 shrink-0" aria-hidden="true" />
        <span class="truncate">{m.course_unit_previous()}</span>
      </Button>
    {:else}
      <span class="hidden sm:block" aria-hidden="true"></span>
    {/if}

    {#if canTrack}
      <Button
        variant={completed ? 'default' : 'secondary'}
        size="sm"
        aria-pressed={completed}
        disabled={busy}
        data-testid="unit-lesson-complete"
        class="gap-1.5 roomy:min-h-touch"
        onclick={() => void course.toggleUnitComplete(unitId)}
      >
        {#if completed}
          <CircleCheckIcon class="size-4 shrink-0" aria-hidden="true" />
          {m.course_unit_completed()}
        {:else}
          <CircleIcon class="size-4 shrink-0" aria-hidden="true" />
          {m.course_unit_mark_complete()}
        {/if}
      </Button>
    {/if}

    {#if next}
      {@const nextTitle = unitLabel(next.title)}
      <Button
        variant="outline"
        size="sm"
        href={unitHref ? unitHref(next.id) : undefined}
        aria-label={m.course_unit_next_to({ title: nextTitle })}
        title={nextTitle}
        data-testid="unit-lesson-next"
        class="ml-auto max-w-full min-w-0 gap-1.5 sm:ml-0 roomy:min-h-touch"
        onclick={(event: MouseEvent) => {
          handleNavigate(event, next.id);
        }}
      >
        <span class="truncate">{m.course_unit_next()}</span>
        <ArrowRightIcon class="size-4 shrink-0" aria-hidden="true" />
      </Button>
    {:else}
      <span class="hidden sm:block" aria-hidden="true"></span>
    {/if}
  </nav>
{/if}
