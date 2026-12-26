<!--
  A choice of one among a few, as buttons side by side: the one chosen is
  pressed (`aria-pressed`). The size is that of the app's toggle buttons.
-->
<script lang="ts" generics="Value extends string">
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    /** What is chosen, for a screen reader. */
    label: string;
    choices: readonly {
      value: Value;
      label: string;
      testId: string;
      disabled?: boolean | undefined;
      /** The id of what says why it is off. */
      describedBy?: string | undefined;
    }[];
    value: Value;
    onchange: (value: Value) => void;
  }

  let { label, choices, value, onchange }: Props = $props();
</script>

<div class="choices" role="group" aria-label={label}>
  {#each choices as choice (choice.value)}
    <Button
      variant="outline"
      aria-pressed={choice.value === value}
      aria-describedby={choice.describedBy}
      disabled={choice.disabled}
      data-testid={choice.testId}
      class="shrink-0 gap-1.5 px-2.5 roomy:h-touch roomy:px-3"
      onclick={() => {
        onchange(choice.value);
      }}
    >
      {choice.label}
    </Button>
  {/each}
</div>

<style>
  .choices {
    display: flex;
    flex-wrap: wrap;
    gap: 0.25rem;
  }
  /* Not `aria-pressed:` classes: in the dark the outline button's own `dark:` ones win over them. */
  .choices :global([aria-pressed='true']) {
    border-color: var(--primary);
    background: color-mix(in oklab, var(--primary) 12%, transparent);
    color: var(--primary);
  }
</style>
