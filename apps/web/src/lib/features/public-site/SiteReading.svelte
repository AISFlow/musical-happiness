<!--
  How long a page of a published site takes to read, how much text it has and how many
  sections, in a line under its title. A page with no words says nothing.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';

  import { readingOf } from './site-reading.ts';

  let { body, sections }: { body: unknown; sections: number } = $props();

  const counted = (value: number): string => value.toLocaleString(getLocale());
  const reading = $derived(readingOf(body));
  // Korean counts a text by its letters, English by its words.
  const length = $derived(getLocale() === 'ko' ? reading.characters : reading.words);
</script>

{#if reading.words > 0}
  <p data-testid="site-reading" data-print-hide>
    <span>{m.site_reading_minutes({ minutes: counted(reading.minutes) })}</span>
    <span>
      {length === 1
        ? m.site_reading_length_one()
        : m.site_reading_length({ count: counted(length) })}
    </span>
    {#if sections > 0}
      <span>
        {sections === 1
          ? m.site_reading_sections_one()
          : m.site_reading_sections({ count: counted(sections) })}
      </span>
    {/if}
  </p>
{/if}

<style>
  p {
    display: flex;
    flex-wrap: wrap;
    gap: 0 1rem;
    margin-block: -0.75rem 1.25rem;
    color: var(--muted-foreground);
    font-size: 0.875rem;
    font-variant-numeric: tabular-nums;
  }
</style>
