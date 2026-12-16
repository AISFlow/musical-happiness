<!--
  A button that is only an icon. 32 pixels for a mouse; in the roomy density
  (a finger, or the reader's choice) it grows to the smallest side a finger
  can hit (`--spacing-touch`).

  `label` is not optional: a tooltip does not show without hover, so the name
  for a screen reader is the only name the button has.
-->
<script lang="ts">
  import type { HTMLButtonAttributes } from 'svelte/elements';

  import { Button } from '$lib/ui/button/index.js';
  import * as Tooltip from '$lib/ui/tooltip/index.js';

  type Props = HTMLButtonAttributes & {
    /** What the button does, for a screen reader. */
    label: string;
    variant?: 'ghost' | 'quiet' | 'outline' | 'secondary';
    ref?: HTMLElement | null;
    /** Override tooltip copy, or pass `false` to disable the styled tooltip. */
    tooltip?: string | false;
    /** Placement of the styled tooltip; defaults to `'bottom'`. */
    tooltipSide?: 'bottom' | 'top' | 'left' | 'right';
  };

  let {
    label,
    variant = 'ghost',
    ref = $bindable(null),
    class: className,
    title,
    tooltip,
    tooltipSide = 'bottom',
    children,
    ...rest
  }: Props = $props();

  // The generated button takes the attributes of a button and of a link at once;
  // those of a button alone do not fit its type.
  const passed = $derived<Record<string, unknown>>(rest);
  const tipText = $derived(tooltip === false ? undefined : (tooltip ?? (title || label)));
  const expanded = $derived(
    passed['aria-expanded'] === true ||
      passed['aria-expanded'] === 'true' ||
      passed['data-state'] === 'open',
  );
</script>

<Tooltip.Tip
  text={tipText}
  side={tooltipSide}
  suppressed={expanded}
  disabled={Boolean(rest.disabled)}
>
  {#snippet child({ props: tipProps }: { props: Record<string, unknown> })}
    <Button
      bind:ref
      {variant}
      size="icon"
      aria-label={label}
      class={['roomy:size-touch', className]}
      {...Tooltip.mergeTipProps(tipProps, passed)}
    >
      {@render children?.()}
    </Button>
  {/snippet}
</Tooltip.Tip>
