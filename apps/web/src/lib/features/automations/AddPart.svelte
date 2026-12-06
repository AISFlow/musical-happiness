<!--
  Adding a part to a rule: a kind is chosen, then "Add" adds one of it.
  Choosing adds nothing: a closed select's arrow keys change its value as
  they go (in Chromium and WebKit, each a `change`), so that a select that
  added on `change` would add a part for every arrow pressed.
-->
<script lang="ts" generics="Kind extends string">
  import PlusIcon from '@lucide/svelte/icons/plus';
  import { untrack } from 'svelte';

  import { Button } from '$lib/ui/button/index.js';

  import Choice from './Choice.svelte';

  interface Props {
    /** What the select of kinds is called. */
    label: string;
    /** What the button says. */
    add: string;
    kinds: readonly { value: Kind; label: string }[];
    onadd: (kind: Kind) => void;
    /** The button's test id; the select's is it with `-kind`. */
    testId: string;
  }

  let { label, add, kinds, onadd, testId }: Props = $props();

  let kind = $state(untrack(() => kinds[0]?.value));
</script>

<div class="flex min-w-0 flex-wrap items-end gap-2">
  <div class="min-w-0 flex-1 basis-40">
    <Choice
      {label}
      value={kind ?? ''}
      options={kinds}
      testId={`${testId}-kind`}
      onchange={(chosen: string) => {
        kind = kinds.find((one) => one.value === chosen)?.value ?? kind;
      }}
    />
  </div>
  <Button
    variant="outline"
    class="min-h-touch"
    disabled={kind === undefined}
    data-testid={testId}
    onclick={() => {
      if (kind !== undefined) onadd(kind);
    }}
  >
    <PlusIcon aria-hidden="true" />
    {add}
  </Button>
</div>
