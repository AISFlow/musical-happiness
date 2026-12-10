<!--
  The button that copies a paper's citation (`[@key]`) in the library's panel
  (PaperDetailPanel.svelte), which fetches it apart: the copy button the app
  shares, held by this alone, so that the library's page names no chunk more
  in the shell.
-->
<script lang="ts">
  import CopyButton from '$lib/components/copy-button/CopyButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';

  interface Props {
    /** The citation, as written: `[@key]`. */
    cite: string;
    onCopied: () => void;
    onFailed: () => void;
  }

  let { cite, onCopied, onFailed }: Props = $props();
</script>

<CopyButton
  iconOnly
  variant="ghost"
  text={cite}
  label={m.library_copy_citation_named({ citation: cite })}
  testId="library-copy-citation"
  {onCopied}
  {onFailed}
/>
