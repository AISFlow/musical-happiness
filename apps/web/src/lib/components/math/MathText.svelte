<!--
  Strictly lazy KaTeX text renderer for flashcards, study unit notes, and card
  excerpts. Plain text without active `$...$` or `$$...$$` tokens renders with
  zero dynamic imports and zero KaTeX network requests. When math tokens exist,
  `$lib/editor/math.ts` (`trust: false`, strict HTML extension refusal,
  `maxExpand: 1000`, `maxSize: 20`, fresh `macros: {}`, DOM depth/node bounds)
  is loaded through the cancellable `createAsyncEngineLifecycle` controller.
-->
<script lang="ts">
  import { createAsyncEngineLifecycle } from '$lib/logic/async-engine.ts';
  import { parseMathTokens, type MathToken } from '$lib/logic/math-tokens.ts';

  interface Props {
    text: string;
    class?: string | undefined;
    testId?: string | undefined;
  }

  let { text, class: className, testId }: Props = $props();

  const tokens = $derived<MathToken[]>(parseMathTokens(text));
  const hasMath = $derived(tokens.some((token) => token.kind !== 'text'));
  const plainText = $derived(
    tokens.length === 1 && tokens[0]?.kind === 'text' ? tokens[0].text : text,
  );

  const lifecycle = createAsyncEngineLifecycle();

  function attachMath(root: HTMLSpanElement): () => void {
    const currentTokens = tokens;
    return lifecycle.mount({
      load: async () => {
        const mod = await import('$lib/editor/math.ts');
        const library = await mod.loadMath();
        return { library, drawMath: mod.drawMath };
      },
      create: ({ library, drawMath }) => {
        const slots = Array.from(root.querySelectorAll<HTMLElement>('[data-math-slot]'));
        for (const slot of slots) {
          const index = Number(slot.dataset.mathIndex);
          const token = currentTokens[index];
          if (!token || token.kind === 'text') continue;
          const result = drawMath(library, slot, token.latex, token.kind === 'display');
          if (result.ok) {
            slot.dataset.mathState = 'drawn';
            slot.setAttribute('role', 'math');
            slot.setAttribute('aria-label', token.latex);
          } else {
            slot.dataset.mathState = 'error';
            slot.removeAttribute('role');
            slot.removeAttribute('aria-label');
            slot.textContent = token.raw;
          }
        }
        return slots;
      },
      destroy: (slots) => {
        for (const slot of slots) {
          if (!slot.isConnected) continue;
          const index = Number(slot.dataset.mathIndex);
          const token = currentTokens[index];
          slot.removeAttribute('data-math-state');
          slot.removeAttribute('role');
          slot.removeAttribute('aria-label');
          if (token && token.kind !== 'text') slot.textContent = token.raw;
        }
      },
    });
  }
</script>

{#if !hasMath}
  <span class={className} data-testid={testId}>{plainText}</span>
{:else}
  {#key text}
    <span {@attach attachMath} class={className} data-testid={testId}>
      {#each tokens as token, index (index)}
        {#if token.kind === 'text'}
          {token.text}
        {:else if token.kind === 'display'}
          <span
            class="math-display-slot block overflow-x-auto text-center"
            data-math-slot=""
            data-math-kind="display"
            data-math-index={index}
          >
            {token.raw}
          </span>
        {:else}
          <span
            class="math-inline-slot inline-block max-w-full overflow-x-auto"
            data-math-slot=""
            data-math-kind="inline"
            data-math-index={index}
          >
            {token.raw}
          </span>
        {/if}
      {/each}
    </span>
  {/key}
{/if}

<style>
  .math-display-slot {
    margin-block: 0.375rem;
  }

  .math-inline-slot {
    vertical-align: baseline;
  }
</style>
