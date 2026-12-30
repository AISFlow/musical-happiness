<!--
  The button that copies the page open as Markdown. What the browser answers once the page
  is gone, and this with it, is told to nobody: it would be said of the page drawn instead.
-->
<script lang="ts">
  import { onDestroy } from 'svelte';

  import CopyButton from '$lib/components/copy-button/CopyButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';

  interface Props {
    markdown: () => string;
    /** Whether the browser let the page be copied, each time it was asked. */
    onanswer: (copied: boolean) => void;
  }

  let { markdown, onanswer }: Props = $props();

  let gone = false;
  onDestroy(() => {
    gone = true;
  });
  function answer(copied: boolean): void {
    if (!gone) onanswer(copied);
  }
</script>

<CopyButton
  text={markdown()}
  label={m.site_copy_markdown()}
  iconOnly
  variant="ghost"
  testId="site-copy-markdown"
  onCopied={() => {
    answer(true);
  }}
  onFailed={() => {
    answer(false);
  }}
/>
