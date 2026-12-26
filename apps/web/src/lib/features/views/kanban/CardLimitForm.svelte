<!-- The field a column's card limit is entered in (CardLimit.svelte): made anew each time it opens. -->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import { MAX_CARD_LIMIT, parseCardLimit } from './card-limits.ts';

  interface Props {
    limit: number | undefined;
    /** Stores the limit entered; undefined takes the one there is away. */
    onSet: (limit: number | undefined) => void;
  }

  let { limit, onSet }: Props = $props();

  const uid = $props.id();
  let draft = $derived(limit?.toString() ?? '');
  const entered = $derived(parseCardLimit(draft));
  /** Something is typed, and it is no limit. */
  const refused = $derived(draft.trim() !== '' && entered === undefined);
</script>

<form
  class="flex flex-col gap-2 p-2"
  data-testid="card-limit-form"
  onsubmit={(event) => {
    event.preventDefault();
    if (entered !== undefined) onSet(entered);
  }}
>
  <label for="{uid}-limit" class="text-sm font-medium">{m.kanban_limit_field()}</label>
  <Input
    id="{uid}-limit"
    bind:value={draft}
    inputmode="numeric"
    autocomplete="off"
    enterkeyhint="done"
    aria-invalid={refused ? 'true' : undefined}
    aria-describedby="{uid}-about"
    data-picker-focus
    class="roomy:h-touch roomy:text-base"
  />
  <p
    id="{uid}-about"
    role={refused ? 'alert' : undefined}
    class={['max-w-72 text-xs', refused ? 'text-destructive' : 'text-muted-foreground']}
  >
    {refused ? m.kanban_limit_range({ max: MAX_CARD_LIMIT }) : m.kanban_limit_about()}
  </p>
  <div class="flex justify-end gap-2">
    {#if limit !== undefined}
      <Button
        type="button"
        variant="ghost"
        class="roomy:h-touch"
        onclick={() => {
          onSet(undefined);
        }}
      >
        {m.kanban_limit_remove()}
      </Button>
    {/if}
    <Button type="submit" class="roomy:h-touch" disabled={entered === undefined}>
      {m.kanban_limit_save()}
    </Button>
  </div>
</form>
