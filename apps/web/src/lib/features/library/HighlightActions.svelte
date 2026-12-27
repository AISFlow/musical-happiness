<!--
  What is done with one annotation of a paper: its quote copied with its page and the
  paper's citation, or put into a page or a response (InsertHighlightDialog.svelte, which
  the section opens). Where the browser lets nothing write the clipboard, the text is shown
  to be selected.

  Fetched apart by PaperAnnotationsSection.svelte, as PaperCitationActions.svelte is and for
  the same reason: the library's page itself is to hold no module that another chunk holds.
-->
<script lang="ts">
  import CornerDownRightIcon from '@lucide/svelte/icons/corner-down-right';

  import CopyButton from '$lib/components/copy-button/CopyButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { LibraryAnnotation, LibraryItemView } from '$lib/state/library-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { citedQuote, quoteMarkdown } from './cited-quote.ts';

  interface Props {
    annotation: LibraryAnnotation;
    paper: LibraryItemView;
    onInsert: () => void;
  }

  let { annotation, paper, onInsert }: Props = $props();

  const text = $derived(quoteMarkdown(citedQuote(annotation, paper)));
  let refused = $state(false);
</script>

<div class="flex flex-wrap items-center gap-2" data-testid="library-highlight-actions">
  <CopyButton
    variant="ghost"
    size="sm"
    {text}
    label={m.library_highlight_copy()}
    testId="library-highlight-copy"
    onCopied={() => {
      refused = false;
    }}
    onFailed={() => {
      refused = true;
    }}
  />
  <Button
    type="button"
    variant="ghost"
    size="sm"
    class="roomy:min-h-touch"
    data-testid="library-highlight-insert"
    onclick={onInsert}
  >
    <CornerDownRightIcon aria-hidden="true" />
    {m.library_highlight_insert()}
  </Button>
</div>
<p role="alert" class="text-xs text-destructive empty:hidden">
  {refused ? m.library_copy_failed() : ''}
</p>
{#if refused}
  <textarea
    readonly
    rows="4"
    aria-label={m.library_copy_failed()}
    value={text}
    data-testid="library-highlight-by-hand"
    class="w-full resize-y rounded-md border border-input-border bg-background px-3 py-2 font-mono text-base text-foreground placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none fine:md:text-xs"
    onfocus={(event) => {
      event.currentTarget.select();
    }}></textarea>
{/if}
