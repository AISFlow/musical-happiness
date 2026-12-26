<!--
  A paper's citation, copied by one press as a page here writes it (`[@key]`), as an entry
  of BibTeX, or as a reference of APA. Where the browser lets nothing write the clipboard,
  the text is shown to be selected.

  PaperDetailPanel.svelte fetches this apart: the copy button the app shares is held by
  this alone, so that the library's page names no chunk more in the shell.
-->
<script lang="ts">
  import CopyButton from '$lib/components/copy-button/CopyButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    apaReference,
    bibtexOf,
    citationOf,
    type CitedPaper,
  } from '$lib/logic/citation-export.ts';
  import { hasCitekey } from '$lib/logic/citation-export-key.ts';

  let { paper }: { paper: CitedPaper } = $props();

  const cite = $derived(citationOf(paper));
  const bibtex = $derived(bibtexOf(paper));
  const apa = $derived(apaReference(paper));

  /** What the browser last refused to copy: said until something is copied, for its paper alone. */
  let refused = $state<string | undefined>(undefined);
  const toSelect = $derived(
    refused !== undefined && [cite, bibtex, apa].includes(refused) ? refused : undefined,
  );
</script>

{#snippet copy(id: string, text: string, label: string, iconOnly: boolean)}
  <CopyButton
    {iconOnly}
    variant={iconOnly ? 'ghost' : 'outline'}
    size={iconOnly ? undefined : 'sm'}
    {text}
    {label}
    testId="library-copy-{id}"
    onCopied={() => {
      refused = undefined;
    }}
    onFailed={() => {
      refused = text;
    }}
  />
{/snippet}

<div class="flex flex-col gap-2 text-xs text-muted-foreground" data-testid="library-cite-actions">
  <div class="flex flex-wrap items-center gap-2">
    <span class="flex min-w-0 items-center gap-1">
      <code class="rounded bg-muted px-1.5 py-0.5 break-all" data-testid="library-citation">
        {cite}
      </code>
      {@render copy('citation', cite, m.library_copy_citation_named({ citation: cite }), true)}
    </span>
    {@render copy('bibtex', bibtex, m.library_copy_bibtex(), false)}
    {@render copy('apa', apa, m.library_copy_apa(), false)}
  </div>
  {#if !hasCitekey(paper)}
    <p data-testid="library-citation-made">{m.library_citation_made({ citation: cite })}</p>
  {/if}
  <!-- In the page from the start: a live region made with its words is often not read. -->
  <p role="alert" class="text-destructive empty:hidden">
    {toSelect === undefined ? '' : m.library_copy_failed()}
  </p>
  {#if toSelect !== undefined}
    <textarea
      readonly
      rows="4"
      aria-label={m.library_copy_failed()}
      value={toSelect}
      data-testid="library-copy-by-hand"
      class="w-full resize-y rounded-md border border-input-border bg-background px-3 py-2 font-mono text-base text-foreground placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none fine:md:text-xs"
      onfocus={(event) => {
        event.currentTarget.select();
      }}></textarea>
  {/if}
</div>
