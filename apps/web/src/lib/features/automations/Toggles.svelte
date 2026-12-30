<!--
  A choice of one among a few, as buttons side by side: the one chosen is
  pressed (`aria-pressed`). A finger's size on a phone.
-->
<script lang="ts" generics="Value extends string">
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    /** What is chosen, for a screen reader. */
    label: string;
    choices: readonly { value: Value; label: string }[];
    value: Value;
    /** The test id of a button is it with `-` and its value. */
    testId: string;
    onchange: (value: Value) => void;
  }

  let { label, choices, value, testId, onchange }: Props = $props();
</script>

<div class="flex flex-wrap gap-1" role="group" aria-label={label}>
  {#each choices as choice (choice.value)}
    <Button
      variant="outline"
      aria-pressed={choice.value === value}
      data-testid={`${testId}-${choice.value}`}
      class="shrink-0 px-2.5 roomy:h-touch roomy:px-3"
      onclick={() => {
        onchange(choice.value);
      }}
    >
      {choice.label}
    </Button>
  {/each}
</div>

<style>
  /* Not `aria-pressed:` classes: in the dark the outline button's own `dark:` ones win over them. */
  div :global([aria-pressed='true']) {
    border-color: var(--primary);
    background: color-mix(in oklab, var(--primary) 12%, transparent);
    color: var(--primary);
  }
</style>
