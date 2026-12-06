<!--
  The days after today a rule sets a date to (before it, below zero): a whole
  number within the server's bounds. What is typed stays as it is typed, the
  rule's value never written over it, so that "-" on the way to "-3" is kept;
  the rule takes the number once it is one, and is not ready while it is not
  (an empty field, a lone "-", a fraction, past the bounds), which is said
  under the field.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Input } from '$lib/ui/input/index.js';

  import { DAYS_MAX, daysOf } from './rule-draft.ts';

  interface Props {
    days: number | undefined;
    /** Takes the days as they are typed: `NaN` while what is typed is no whole number in bounds. */
    onchange: (days: number) => void;
  }

  let { days, onchange }: Props = $props();
  const uid = $props.id();

  // Shown once, as the field opens: after that the field holds what is typed.
  const typed = untrack(() => String(days ?? 0));
  let wrong = $state(false);
</script>

<label class="grid gap-1 text-sm">
  {m.automation_days()}
  <Input
    type="number"
    class="min-h-touch"
    min={-DAYS_MAX}
    max={DAYS_MAX}
    step={1}
    value={typed}
    aria-invalid={wrong}
    aria-describedby={wrong ? `${uid}-wrong` : undefined}
    data-testid="automation-action-days"
    oninput={(event: Event & { currentTarget: HTMLInputElement }) => {
      const field = event.currentTarget;
      // A field that holds what is no number ("-") reads as empty, and is not valid.
      const taken = field.validity.valid ? daysOf(field.value) : undefined;
      wrong = taken === undefined;
      onchange(taken ?? Number.NaN);
    }}
  />
</label>
{#if wrong}
  <p id="{uid}-wrong" class="text-sm text-destructive" data-testid="automation-action-days-wrong">
    {m.automation_days_wrong({ max: String(DAYS_MAX) })}
  </p>
{/if}
