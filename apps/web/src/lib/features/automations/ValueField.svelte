<!--
  A value of a property a rule compares with or sets, as the property takes it:
  one of its options, checked or not, or text. `any` adds a first choice of no
  value at all (the empty string), for "changes to any value".
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { PropertyTemplate } from '$lib/logic/wire.ts';
  import { Input } from '$lib/ui/input/index.js';

  import Choice from './Choice.svelte';
  import { TEXT_MAX } from './rule-draft.ts';

  interface Props {
    property: PropertyTemplate | undefined;
    label: string;
    value: string;
    onchange: (value: string) => void;
    any?: string | undefined;
    testId?: string | undefined;
  }

  let { property, label, value, onchange, any, testId }: Props = $props();

  const choices = $derived.by(() => {
    const first = any === undefined ? [] : [{ value: '', label: any }];
    if (property?.type === 'select' || property?.type === 'multiSelect') {
      return [
        ...first,
        ...property.options.map((option) => ({ value: option.id, label: option.label })),
      ];
    }
    if (property?.type === 'checkbox') {
      return [
        ...first,
        { value: 'true', label: m.automation_checked() },
        { value: 'false', label: m.automation_unchecked() },
      ];
    }
    return undefined;
  });
</script>

{#if choices}
  <Choice {label} {value} options={choices} {onchange} {testId} />
{:else}
  <label class="grid min-w-0 gap-1 text-sm">
    {label}
    <Input
      class="min-h-touch"
      {value}
      placeholder={any}
      maxlength={TEXT_MAX}
      data-testid={testId}
      oninput={(event: Event & { currentTarget: HTMLInputElement }) => {
        onchange(event.currentTarget.value);
      }}
    />
  </label>
{/if}
