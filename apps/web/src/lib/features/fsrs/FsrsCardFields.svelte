<!--
  What a flashcard says, as it is written: its front, with the selection made a blank of a
  cloze card, its back, a preview of both, and its tags. The dialogs that make a card and
  edit one share it.
-->
<script lang="ts">
  import { FSRS } from '$lib/api/contract-bounds.ts';
  import MathText from '$lib/components/math/MathText.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { wrapSelectionAsCloze } from '$lib/logic/fsrs-cloze.ts';
  import type { FsrsCardKind } from '$lib/state/fsrs-types.ts';

  import FsrsClozeText from './FsrsClozeText.svelte';

  interface Props {
    front: string;
    back: string;
    /** The tags as they are typed. */
    tags: string;
    cardKind: FsrsCardKind;
    /** The deletion a cloze card asks for: the one a selection is made, and the preview hides. */
    clozeIndex?: number;
    showPreview: boolean;
    onEdited: () => void;
  }

  let {
    front = $bindable(),
    back = $bindable(),
    tags = $bindable(),
    cardKind,
    clozeIndex = 1,
    showPreview,
    onEdited,
  }: Props = $props();

  const uid = $props.id();
  let frontInput = $state<HTMLTextAreaElement | undefined>(undefined);

  function wrapCloze(): void {
    const start = frontInput?.selectionStart ?? front.length;
    const end = frontInput?.selectionEnd ?? front.length;
    const next = wrapSelectionAsCloze(front, start, end, clozeIndex);
    front = next.text;
    onEdited();
    requestAnimationFrame(() => {
      frontInput?.focus();
      frontInput?.setSelectionRange(next.caret, next.caret);
    });
  }
</script>

<div class="flex flex-col gap-1.5">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <label for="{uid}-front" class="text-xs font-medium text-foreground">
      {m.fsrs_create_front()}
    </label>
    {#if cardKind === 'cloze'}
      <button
        type="button"
        data-testid="fsrs-wrap-cloze"
        class="rounded border border-border bg-muted/50 px-2 py-0.5 text-xs text-foreground hover:bg-muted"
        onclick={wrapCloze}
      >
        {m.fsrs_create_wrap_cloze({ syntax: `{{c${String(clozeIndex)}::…}}` })}
      </button>
    {/if}
  </div>
  <textarea
    id="{uid}-front"
    bind:this={frontInput}
    bind:value={front}
    rows="3"
    maxlength={FSRS.cardTextMaxChars}
    placeholder={cardKind === 'cloze'
      ? m.fsrs_create_front_cloze_placeholder({ example: '{{c1::$e^{i\\pi} + 1 = 0$}}' })
      : m.fsrs_create_front_qa_placeholder()}
    data-testid="fsrs-front-input"
    class="w-full resize-y rounded-md border border-input-border bg-background px-3 py-2 text-base text-foreground placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none fine:md:text-sm"
  ></textarea>
</div>

<div class="flex flex-col gap-1.5">
  <label for="{uid}-back" class="text-xs font-medium text-foreground">
    {m.fsrs_create_back()}
  </label>
  <textarea
    id="{uid}-back"
    bind:value={back}
    rows="2"
    maxlength={FSRS.cardTextMaxChars}
    placeholder={m.fsrs_create_back_placeholder()}
    data-testid="fsrs-back-input"
    class="w-full resize-y rounded-md border border-input-border bg-background px-3 py-2 text-base text-foreground placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none fine:md:text-sm"
  ></textarea>
</div>

{#if showPreview}
  <div
    class="flex flex-col gap-2 rounded-lg border bg-muted/30 p-3 text-sm"
    data-testid="fsrs-create-preview-box"
  >
    <FsrsClozeText {cardKind} {front} {clozeIndex} revealed={false} />
    {#if back.trim() !== ''}
      <div class="border-t pt-2 text-muted-foreground">
        <MathText text={back} />
      </div>
    {/if}
  </div>
{/if}

<label class="flex flex-col gap-1 text-xs font-medium text-foreground">
  <span>{m.fsrs_create_tags()}</span>
  <input
    type="text"
    bind:value={tags}
    placeholder={m.fsrs_create_tags_placeholder()}
    data-testid="fsrs-tags-input"
    class="min-h-9 rounded-md border border-input-border bg-background px-3 text-base font-normal text-foreground placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none fine:md:text-sm roomy:min-h-touch"
  />
</label>
