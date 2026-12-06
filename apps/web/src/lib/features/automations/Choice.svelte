<!--
  One choice of a rule's part: a label over a native select, which a phone
  opens as its own picker, 16px and a finger's height. It shows `value`
  alone: a choice not taken (one that adds a part) leaves it as it was.
-->
<script lang="ts">
  interface Props {
    label: string;
    value: string;
    options: readonly { value: string; label: string }[];
    onchange: (value: string) => void;
    testId?: string | undefined;
  }

  let { label, value, options, onchange, testId }: Props = $props();
</script>

<label class="grid min-w-0 gap-1 text-sm">
  {label}
  <select
    class="min-h-touch w-full min-w-0 rounded-lg border border-input-border bg-transparent px-2.5 text-base fine:md:text-sm"
    {value}
    data-testid={testId}
    onchange={(event) => {
      const chosen = event.currentTarget.value;
      // It shows what it is given: what is chosen comes back as `value` once it is taken.
      event.currentTarget.value = value;
      onchange(chosen);
    }}
  >
    {#each options as option (option.value)}
      <option value={option.value}>{option.label}</option>
    {/each}
  </select>
</label>
