<!--
  A text file in the studio: its text in a field, beside it how it reads, or
  only how it reads ("편집" / "분할" / "읽기"). Markdown reads as a body of
  the app does: read into the app's own blocks (editor/markdown.ts) and drawn
  as a body is (BodyView.svelte), so that nothing of it is taken as markup to
  run; other text reads as itself. Split on a narrow screen, the two are one
  over the other.
-->
<script lang="ts">
  import BodyView from '$lib/editor/BodyView.svelte';
  import { markdownToBlocks } from '$lib/editor/markdown.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';

  import type { TextMode } from './studio-view.ts';

  interface Props {
    name: string;
    text: string;
    markdown: boolean;
    mode: TextMode;
    readOnly: boolean;
    onText: (text: string) => void;
  }

  let { name, text, markdown, mode, readOnly, onText }: Props = $props();

  const preview = $derived(
    markdown && mode !== 'edit'
      ? { type: 'doc', content: markdownToBlocks(text).content }
      : undefined,
  );
</script>

<div
  class={[
    'studio-text mx-auto grid h-full min-h-0 w-full max-w-[min(100%,110rem)] gap-3',
    mode === 'split' && 'grid-rows-2 md:grid-cols-2 md:grid-rows-1',
  ]}
  data-testid="studio-text"
  data-mode={mode}
>
  {#if mode !== 'read'}
    <textarea
      class="studio-paper min-h-48 w-full resize-none rounded-md bg-background p-4 font-mono text-sm leading-relaxed text-foreground shadow-sm ring-1 ring-border outline-none focus-visible:ring-2 focus-visible:ring-ring"
      aria-label={m.documentStudio_text_label({ name })}
      value={text}
      readonly={readOnly}
      spellcheck="true"
      data-testid="studio-text-field"
      oninput={(event) => {
        onText(event.currentTarget.value);
      }}></textarea>
  {/if}
  {#if mode !== 'edit'}
    <section
      class="studio-paper min-h-48 overflow-auto rounded-md bg-background p-4 shadow-sm ring-1 ring-border"
      aria-label={m.documentStudio_preview()}
      data-testid="studio-text-preview"
    >
      {#if preview}
        <BodyView doc={preview} zoomImages={false} />
      {:else}
        <pre class="m-0 font-sans text-sm leading-relaxed whitespace-pre-wrap">{text}</pre>
      {/if}
    </section>
  {/if}
</div>
