<!--
  What a flashcard says, as it is written: its front, with the selection made a blank of a
  cloze card, its back, a preview of both, and its tags: those it has, each to take off, and
  those typed to add. The dialogs that make a card and edit one share it.
-->
<script lang="ts">
  import XIcon from '@lucide/svelte/icons/x';

  import { FSRS } from '$lib/api/contract-bounds.ts';
  import MathText from '$lib/components/math/MathText.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { wrapSelectionAsCloze } from '$lib/logic/fsrs-cloze.ts';
  import type { FsrsCardKind } from '$lib/state/fsrs-types.ts';

  import FsrsClozeText from './FsrsClozeText.svelte';

  interface Props {
    front: string;
    back: string;
    /** The tags to add, as they are typed. */
    tags: string;
    /**
     * The tags the card has, whole: an imported one may hold a comma or start with `#`, and
     * would come back as another once it was read from the field.
     */
    kept?: readonly string[];
    /** What is typed now would not be sent. */
    disabled?: boolean;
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
    kept = $bindable([]),
    disabled = false,
    cardKind,
    clozeIndex = 1,
    showPreview,
    onEdited,
  }: Props = $props();

  const uid = $props.id();
  let frontInput = $state<HTMLTextAreaElement | undefined>(undefined);
  let tagsInput = $state<HTMLInputElement>();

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
        {disabled}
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
    {disabled}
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
    {disabled}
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

<div class="flex flex-col gap-1">
  <label for="{uid}-tags" class="text-xs font-medium text-foreground">{m.fsrs_create_tags()}</label>
  {#if kept.length > 0}
    <ul class="flex flex-wrap items-center gap-1.5" data-testid="fsrs-kept-tags">
      {#each kept as tag (tag)}
        <li
          class="inline-flex min-w-0 items-center gap-1 rounded-full bg-accent px-2 py-0.5 text-xs font-medium text-accent-foreground"
        >
          <span class="min-w-0 wrap-anywhere">#{tag}</span>
          <button
            type="button"
            {disabled}
            data-testid="fsrs-tag-remove"
            data-tag={tag}
            class="inline-flex items-center justify-center rounded-full p-0.5 hover:bg-muted roomy:min-h-touch roomy:min-w-touch"
            aria-label={m.fsrs_edit_tag_remove({ tag })}
            onclick={() => {
              kept = kept.filter((one) => one !== tag);
              tagsInput?.focus();
            }}
          >
            <XIcon class="size-3" aria-hidden="true" />
          </button>
        </li>
      {/each}
    </ul>
  {/if}
  <input
    id="{uid}-tags"
    bind:this={tagsInput}
    type="text"
    bind:value={tags}
    {disabled}
    placeholder={m.fsrs_create_tags_placeholder()}
    data-testid="fsrs-tags-input"
    class="min-h-9 rounded-md border border-input-border bg-background px-3 text-base font-normal text-foreground placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none fine:md:text-sm roomy:min-h-touch"
  />
</div>
