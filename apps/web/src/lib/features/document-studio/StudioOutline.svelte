<!--
  The document's outline in the studio's panel: its headings, each with how
  much of the document its section is; one pressed takes the focus to it in
  the document. Over them a field that leaves only the headings with what is
  typed: Enter goes to the first of them, Escape empties the field (and only
  then closes the panel).
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isComposing } from '$lib/keys.ts';
  import { matchParts } from '$lib/logic/wiki-text-match.ts';
  import { Input } from '$lib/ui/input/index.js';

  import { matchingSections, type Section } from './studio-budget.ts';
  import type { Heading } from './studio-outline.ts';

  interface Props {
    sections: readonly Section[];
    onJump: (heading: Heading) => void;
  }

  let { sections, onJump }: Props = $props();

  let query = $state('');
  const filtering = $derived(query.trim() !== '');
  const found = $derived(matchingSections(sections, query));

  function onkeydown(event: KeyboardEvent): void {
    if (isComposing(event)) return;
    if (event.key === 'Escape' && query !== '') {
      event.preventDefault();
      query = '';
    } else if (event.key === 'Enter') {
      event.preventDefault();
      const [first] = found;
      if (first && filtering) onJump(first);
    }
  }
</script>

<nav aria-label={m.documentStudio_outline()} data-testid="studio-outline">
  {#if sections.length === 0}
    <p class="text-sm text-muted-foreground">{m.documentStudio_outline_empty()}</p>
  {:else}
    <Input
      type="search"
      class="mb-2 roomy:min-h-touch"
      aria-label={m.viewer_studio_filter()}
      placeholder={m.viewer_studio_filter()}
      autocomplete="off"
      data-testid="studio-outline-filter"
      bind:value={query}
      {onkeydown}
    />
    <p class="sr-only" role="status">
      {filtering
        ? m.viewer_studio_filter_found({ count: found.length, total: sections.length })
        : ''}
    </p>
    {#if found.length === 0}
      <p class="text-sm text-muted-foreground" data-testid="studio-outline-none">
        {m.viewer_studio_filter_none()}
      </p>
    {/if}
    <ol class="flex flex-col gap-0.5">
      {#each found as section (section.at)}
        <li
          class="flex items-center gap-2"
          style:padding-inline-start="{(section.level - 1) * 0.75}rem"
        >
          <button
            type="button"
            class="min-h-8 min-w-0 flex-1 truncate rounded-sm px-1.5 text-start text-sm hover:bg-accent roomy:min-h-touch"
            data-testid="studio-outline-item"
            onclick={() => {
              onJump(section);
            }}
          >
            {#if filtering}
              {#each matchParts(section.text, query) as part (part.at)}<span
                  class={{ 'font-semibold': part.matched }}
                >
                  {part.text}
                </span>{/each}
            {:else}
              {section.text || '—'}
            {/if}
          </button>
          <span
            class="shrink-0 text-xs text-muted-foreground tabular-nums"
            data-testid="studio-outline-share"
          >
            <span aria-hidden="true">{section.share}%</span>
            <span class="sr-only">{m.viewer_studio_share({ percent: section.share })}</span>
          </span>
        </li>
      {/each}
    </ol>
  {/if}
</nav>
