<!--
  Accessible vertical pane splitter (`role="separator"`, `aria-orientation="vertical"`):
  pointer-captured 60fps mouse/trackpad dragging, hover/focus semantic `--ring`
  highlight bar, double-click reset to default width, ArrowLeft/ArrowRight (`±16px`)
  and Home/End keyboard resizing, and automatic hiding on `compact` mobile screens.
-->
<script lang="ts">
  import { onDestroy } from 'svelte';

  import { clampWidth, KEYBOARD_RESIZE_STEP } from './pane-widths.svelte.ts';
  import { page } from './room.svelte.ts';

  interface Props {
    label: string;
    value: number;
    min: number;
    max: number;
    step?: number;
    /** Multiplier from pointer deltaX (px) to width delta (`1`, `-1`, or `±2` for centered dialogs). */
    dragFactor?: number;
    /** `dock` wraps in a zero-width flex item so sibling coordinates stay exact; `overlay` positions directly. */
    placement?: 'dock' | 'overlay';
    /** Alignment of the 2px highlight line within the pointer hit strip. */
    lineAlign?: 'center' | 'start' | 'end';
    testId?: string | undefined;
    class?: string | undefined;
    onChange: (next: number) => void;
    onReset: () => void;
  }

  let {
    label,
    value,
    min,
    max,
    step = KEYBOARD_RESIZE_STEP,
    dragFactor = 1,
    placement = 'dock',
    lineAlign = 'center',
    testId,
    class: className,
    onChange,
    onReset,
  }: Props = $props();

  const compact = $derived(page.stage === 'compact');
  const clampedNow = $derived(clampWidth(value, min, max));

  let dragging = $state(false);
  let activePointerId: number | undefined;
  let startX = 0;
  let startValue = 0;
  let prevUserSelect = '';
  let prevCursor = '';

  function applyBodyDragStyle(): void {
    if (typeof document === 'undefined') return;
    prevUserSelect = document.body.style.userSelect;
    prevCursor = document.body.style.cursor;
    document.body.style.userSelect = 'none';
    document.body.style.cursor = 'col-resize';
  }

  function clearBodyDragStyle(): void {
    if (typeof document === 'undefined') return;
    document.body.style.userSelect = prevUserSelect;
    document.body.style.cursor = prevCursor;
  }

  function stopDrag(target?: EventTarget | null, pointerId?: number): void {
    if (!dragging) return;
    dragging = false;
    const id = pointerId ?? activePointerId;
    activePointerId = undefined;
    clearBodyDragStyle();
    if (target instanceof HTMLElement && id !== undefined) {
      try {
        if (target.hasPointerCapture(id)) target.releasePointerCapture(id);
      } catch {
        // Synthetic pointer events in JSDOM may not hold an active capture.
      }
    }
  }

  onDestroy(() => {
    stopDrag();
  });

  function onpointerdown(event: PointerEvent): void {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    const el = event.currentTarget as HTMLElement;
    try {
      el.setPointerCapture(event.pointerId);
    } catch {
      // Synthetic events without registered pointerId still proceed.
    }
    activePointerId = event.pointerId;
    startX = event.clientX;
    startValue = clampedNow;
    dragging = true;
    applyBodyDragStyle();
  }

  function onpointermove(event: PointerEvent): void {
    if (!dragging || event.pointerId !== activePointerId) return;
    const delta = (event.clientX - startX) * dragFactor;
    const next = clampWidth(startValue + delta, min, max);
    if (next !== clampedNow) onChange(next);
  }

  function onpointerup(event: PointerEvent): void {
    if (!dragging || event.pointerId !== activePointerId) return;
    event.stopPropagation();
    stopDrag(event.currentTarget, event.pointerId);
  }

  function onpointercancel(event: PointerEvent): void {
    if (!dragging || event.pointerId !== activePointerId) return;
    stopDrag(event.currentTarget, event.pointerId);
  }

  function onlostpointercapture(event: PointerEvent): void {
    if (!dragging || event.pointerId !== activePointerId) return;
    stopDrag(event.currentTarget, event.pointerId);
  }

  function ondblclick(event: MouseEvent): void {
    event.preventDefault();
    event.stopPropagation();
    onReset();
  }

  function onkeydown(event: KeyboardEvent): void {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    if (event.key === 'ArrowRight') {
      event.preventDefault();
      event.stopPropagation();
      onChange(clampWidth(clampedNow + step, min, max));
    } else if (event.key === 'ArrowLeft') {
      event.preventDefault();
      event.stopPropagation();
      onChange(clampWidth(clampedNow - step, min, max));
    } else if (event.key === 'Home') {
      event.preventDefault();
      event.stopPropagation();
      onChange(Math.round(min));
    } else if (event.key === 'End') {
      event.preventDefault();
      event.stopPropagation();
      onChange(Math.round(max));
    }
  }
</script>

{#snippet separator(extraClass: string | undefined)}
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions (a separator that can be moved is a control: the window splitter of ARIA) -->
  <div
    role="separator"
    aria-orientation="vertical"
    aria-label={label}
    aria-valuemin={Math.round(min)}
    aria-valuemax={Math.round(max)}
    aria-valuenow={clampedNow}
    tabindex={0}
    data-testid={testId}
    data-dragging={dragging ? '' : undefined}
    data-print-hide
    class={[
      'group flex w-2 cursor-col-resize touch-none items-stretch select-none focus-visible:outline-none roomy:w-3',
      lineAlign === 'start'
        ? 'justify-start'
        : lineAlign === 'end'
          ? 'justify-end'
          : 'justify-center',
      extraClass,
    ]}
    {onpointerdown}
    {onpointermove}
    {onpointerup}
    {onpointercancel}
    {onlostpointercapture}
    {ondblclick}
    {onkeydown}
  >
    <span
      aria-hidden="true"
      class={[
        'h-full w-0.5 transition-colors',
        dragging
          ? 'bg-ring'
          : 'bg-transparent group-focus-visible:bg-ring can-hover:group-hover:bg-ring/70',
      ]}
    ></span>
  </div>
{/snippet}

{#if !compact}
  {#if placement === 'dock'}
    <div class={['relative z-20 w-0 shrink-0', className]} data-print-hide>
      {@render separator('absolute inset-y-0 -left-1 roomy:-left-1.5')}
    </div>
  {:else}
    {@render separator(`absolute ${className ?? ''}`)}
  {/if}
{/if}
