<!--
  Calm empty-state block: `[optional decorative icon] + [1 calm heading] + [1 brief sentence] + [<= 1 primary CTA]`.

  Follows UI Pattern Atlas v1.3.0 (`empty-state`, `budget-app-start` guide,
  Aesthetic-Usability Effect, Choice Overload): no drop-shadow clutter, clean
  Korean `word-break: keep-all`, `500` heading weight, decorative icon marked
  `aria-hidden="true"`, and at most one clear next action.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { ClassValue } from 'svelte/elements';

  interface Props {
    title: string;
    description?: string;
    headingLevel?: 2 | 3;
    /** Decorative icon snippet (rendered inside `aria-hidden="true"`). */
    icon?: Snippet;
    /** At most one clear primary action button or link. */
    action?: Snippet;
    /** Compact padding for embedded cards/sections; default suits full panes. */
    compact?: boolean;
    /** Outlines the block with a crisp hairline border instead of open whitespace. */
    bordered?: boolean;
    testId?: string;
    class?: ClassValue;
  }

  let {
    title,
    description,
    headingLevel = 2,
    icon,
    action,
    compact = false,
    bordered = false,
    testId,
    class: className,
  }: Props = $props();
</script>

<div
  data-slot="empty-state"
  data-testid={testId}
  class={[
    'flex w-full flex-col items-center justify-center text-center',
    compact ? 'px-4 py-6' : 'h-full px-6 py-8',
    bordered && 'rounded-lg border border-border bg-card',
    className,
  ]}
>
  <div class="flex max-w-md flex-col items-center gap-2">
    {#if icon}
      <div
        aria-hidden="true"
        class="mb-1 flex size-10 items-center justify-center rounded-lg border border-border bg-muted/50 text-muted-foreground"
      >
        {@render icon()}
      </div>
    {/if}
    <svelte:element this={`h${headingLevel}`} class="text-base font-medium text-foreground">
      {title}
    </svelte:element>
    {#if description}
      <p class="text-sm text-muted-foreground">
        {description}
      </p>
    {/if}
    {#if action}
      <div class="mt-2 flex items-center justify-center">
        {@render action()}
      </div>
    {/if}
  </div>
</div>
