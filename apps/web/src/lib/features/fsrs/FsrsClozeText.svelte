<!--
  Renders either a Cloze card (`{{c1::answer::hint}}` / `{{answer}}`) in masked
  or revealed mode, or a Q/A card front, delegating all text runs and revealed
  answers to the strictly lazy `<MathText>` KaTeX component.
-->
<script lang="ts">
  import MathText from '$lib/components/math/MathText.svelte';
  import { parseClozeSegments, type ClozeSegment } from '$lib/logic/fsrs-cloze.ts';
  import type { FsrsCardKind } from '$lib/state/fsrs-types.ts';

  interface Props {
    cardKind: FsrsCardKind;
    front: string;
    clozeIndex?: number;
    revealed?: boolean;
    class?: string | undefined;
    testId?: string | undefined;
  }

  let {
    cardKind,
    front,
    clozeIndex = 1,
    revealed = false,
    class: className,
    testId,
  }: Props = $props();

  const segments = $derived<ClozeSegment[]>(
    cardKind === 'cloze' ? parseClozeSegments(front, clozeIndex) : [],
  );
</script>

<div class={['leading-relaxed break-words whitespace-pre-wrap', className]} data-testid={testId}>
  {#if cardKind === 'qa'}
    <MathText text={front} />
  {:else}
    {#each segments as segment, index (index)}
      {#if segment.kind === 'text'}
        <MathText text={segment.text} />
      {:else if !segment.active}
        <MathText text={segment.answer} />
      {:else if revealed}
        <span
          class="inline-block rounded-md border border-primary/40 bg-primary/10 px-1.5 py-0.5 font-medium text-foreground"
          data-testid="fsrs-cloze-revealed"
        >
          <MathText text={segment.answer} />
        </span>
      {:else}
        <span
          class="inline-block rounded-md border border-dashed border-primary/50 bg-muted px-2 py-0.5 font-medium text-primary"
          data-testid="fsrs-cloze-blank"
        >
          [{segment.hint ?? '…'}]
        </span>
      {/if}
    {/each}
  {/if}
</div>
