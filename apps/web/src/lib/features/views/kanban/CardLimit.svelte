<!--
  How full a column is of the cards its reader wants it to hold at most
  (card-limits.ts): "3 / 5" in its heading, in the colour of a warning and with
  a sign once there are more. Pressing it changes the limit.

  A column without a limit shows nothing here; "Set card limit…" in its menu
  opens the same field (`open`). What it opens at is one element either way, so
  that the field stays where it is as the badge comes and goes.
-->
<script lang="ts">
  import TriangleAlertIcon from '@lucide/svelte/icons/triangle-alert';

  import { PickerPresentation } from '$lib/components/picker-surface/default-presentation.svelte.ts';
  import PickerSurface from '$lib/components/picker-surface/PickerSurface.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import * as Tooltip from '$lib/ui/tooltip/index.js';

  import CardLimitForm from './CardLimitForm.svelte';

  interface Props {
    /** The name the column shows. */
    name: string;
    /** How many cards the column shows. */
    count: number;
    limit: number | undefined;
    /** The field is open. Bindable. */
    open: boolean;
    onSet: (limit: number | undefined) => void;
  }

  let { name, count, limit, open = $bindable(), onSet }: Props = $props();

  const presentation = new PickerPresentation();
  let holder = $state<HTMLElement | null>(null);

  const over = $derived(limit !== undefined && count > limit);
  const label = $derived.by(() => {
    if (limit === undefined) return undefined;
    return over
      ? m.kanban_limit_over({ name, count, limit })
      : m.kanban_limit_within({ name, count, limit });
  });

  /** The badge, or, where the column has none, the button of the column's menu. */
  function opener(): HTMLElement | null | undefined {
    if (limit !== undefined) return holder?.querySelector('button');
    return holder?.closest('[data-column]')?.querySelector<HTMLElement>('[data-column-menu]');
  }
</script>

<span bind:this={holder} class="relative flex shrink-0">
  <PickerSurface
    bind:open
    presentation={presentation.current}
    title={m.kanban_limit_title({ name })}
    returnFocus={opener}
  >
    {#snippet trigger({ props }: { props: Record<string, unknown> })}
      <Tooltip.Tip text={label} suppressed={open}>
        {#snippet child({ props: tipProps }: { props: Record<string, unknown> })}
          <button
            {...Tooltip.mergeTipProps(tipProps, props)}
            type="button"
            aria-label={label}
            data-card-limit={limit}
            data-over={over ? '' : undefined}
            class={limit === undefined
              ? 'pointer-events-none invisible absolute inset-0'
              : [
                  'inline-flex h-7 items-center justify-center gap-1 rounded-full px-2 text-xs tabular-nums outline-none focus-visible:ring-2 focus-visible:ring-ring roomy:h-touch roomy:min-w-touch',
                  over
                    ? 'bg-destructive/10 font-medium text-destructive hover:bg-destructive/20'
                    : 'text-muted-foreground hover:bg-background/60',
                ]}
          >
            {#if limit !== undefined}
              {#if over}<TriangleAlertIcon class="size-3.5 shrink-0" aria-hidden="true" />{/if}
              {count} / {limit}
            {/if}
          </button>
        {/snippet}
      </Tooltip.Tip>
    {/snippet}
    <CardLimitForm
      {limit}
      onSet={(next: number | undefined) => {
        open = false;
        onSet(next);
      }}
    />
  </PickerSurface>
</span>
