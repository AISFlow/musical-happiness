<!--
  What an import skipped or changed, folded under one line: each entry with why
  (the server's code, said in words), and how many more there were past those
  the server lists. Nothing when there is nothing to say.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';

  interface Props {
    warnings: readonly { code: string; entry: string }[];
    /** How many more the server left out of the list. */
    leftOut: number;
    testId?: string;
  }

  let { warnings, leftOut, testId = 'import-warnings' }: Props = $props();

  const WHY: Record<string, () => string> = {
    refused_address: m.import_warning_refused_address,
    no_address: m.import_warning_no_address,
    too_long: m.import_warning_too_long,
    unreadable: m.import_warning_unreadable,
    too_deep: m.import_warning_too_deep,
    left_out: m.import_warning_left_out,
    refused_entry: m.import_warning_refused_entry,
    unfinished: m.import_warning_unfinished,
  };

  function why(code: string): string {
    return (WHY[code] ?? m.import_warning_unreadable)();
  }
</script>

{#if warnings.length > 0}
  <details class="warnings" data-testid={testId}>
    <summary>{m.reader_import_warnings()} ({warnings.length + leftOut})</summary>
    <ul>
      {#each warnings as warning, index (`${index}:${warning.code}`)}
        <li>
          {#if warning.entry}<span class="entry">{warning.entry}</span> —
          {/if}{why(warning.code)}
        </li>
      {/each}
      {#if leftOut > 0}
        <li>{m.reader_import_warnings_more({ count: leftOut })}</li>
      {/if}
    </ul>
  </details>
{/if}

<style>
  .warnings {
    font-size: 0.8125rem;
    color: var(--muted-foreground);
  }

  .warnings summary {
    cursor: pointer;
  }

  .warnings ul {
    display: grid;
    gap: 0.25rem;
    max-height: 12rem;
    margin: 0.5rem 0 0;
    padding-inline-start: 1.25rem;
    overflow-y: auto;
    overscroll-behavior: contain;
  }

  .entry {
    overflow-wrap: anywhere;
    color: var(--foreground);
  }
</style>
