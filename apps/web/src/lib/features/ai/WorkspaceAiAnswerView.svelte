<!--
  Declarative Markdown renderer with inline citations for workspace-wide AI Q&A answers:
  each names its source as a wiki does, `[[page]]` or `[@citekey]`, and is pressed to show
  it (`onCite`; without it, it is only read). Uses `parseCitedMarkdown` and renders Svelte elements
  directly with ZERO `{@html` usage.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';

  import { citedAs, type AnswerSource } from './briefing-page.ts';
  import {
    parseCitedMarkdown,
    type CitationBlock,
    type CitationInline,
  } from './citation-markdown.ts';

  interface Props {
    markdown: string;
    sources: ReadonlyMap<number, AnswerSource>;
    activeCitation?: number | undefined;
    onCite?: ((index: number) => void) | undefined;
  }

  let { markdown, sources, activeCitation, onCite }: Props = $props();

  const blocks = $derived(parseCitedMarkdown(markdown, new Set(sources.keys())));
</script>

{#snippet renderInlines(nodes: readonly CitationInline[])}
  {#each nodes as node, idx (idx)}
    {#if node.kind === 'text'}
      {node.text}
    {:else if node.kind === 'strong'}
      <strong class="font-semibold">{@render renderInlines(node.children)}</strong>
    {:else if node.kind === 'em'}
      <em class="italic">{@render renderInlines(node.children)}</em>
    {:else if node.kind === 'del'}
      <del class="line-through">{@render renderInlines(node.children)}</del>
    {:else if node.kind === 'code'}
      <code class="rounded bg-muted px-1 py-0.5 font-mono text-xs">{node.text}</code>
    {:else if node.kind === 'br'}
      <br />
    {:else if node.kind === 'link'}
      <a
        href={node.href}
        target="_blank"
        rel="noopener noreferrer"
        class="underline underline-offset-2 hover:text-primary"
      >
        {@render renderInlines(node.children)}
      </a>
    {:else}
      {@const source = sources.get(node.index)}
      {@const active = activeCitation === node.index}
      {@const label = source ? citedAs(source) : `[${node.index}]`}
      {#if onCite}
        <button
          type="button"
          data-testid="ai-qa-cite-{node.index}"
          aria-label={m.ai_qa_citation_label({
            index: node.index,
            title: source?.title ?? String(node.index),
          })}
          aria-pressed={active}
          class={[
            'mx-0.5 inline-flex max-w-44 items-center rounded border px-1 py-0.5 text-xs font-medium transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring',
            active
              ? 'border-primary bg-primary text-primary-foreground'
              : 'border-border bg-muted/60 text-foreground hover:bg-muted',
          ]}
          onclick={() => {
            onCite(node.index);
          }}
        >
          <span class="truncate">{label}</span>
        </button>
      {:else}
        <span class="font-medium">{label}</span>
      {/if}
    {/if}
  {/each}
{/snippet}

{#snippet renderBlocks(items: readonly CitationBlock[])}
  {#each items as block, idx (idx)}
    {#if block.kind === 'heading'}
      {#if block.depth === 1}
        <h3 class="text-base font-semibold">{@render renderInlines(block.children)}</h3>
      {:else if block.depth === 2}
        <h4 class="text-sm font-semibold">{@render renderInlines(block.children)}</h4>
      {:else}
        <h5 class="text-sm font-medium">{@render renderInlines(block.children)}</h5>
      {/if}
    {:else if block.kind === 'paragraph'}
      <p class="leading-relaxed">{@render renderInlines(block.children)}</p>
    {:else if block.kind === 'list'}
      {#if block.ordered}
        <ol class="flex flex-col gap-1 pl-4" style="list-style-type: decimal;">
          {#each block.items as item, itemIdx (itemIdx)}
            <li class="leading-relaxed">{@render renderInlines(item)}</li>
          {/each}
        </ol>
      {:else}
        <ul class="flex list-disc flex-col gap-1 pl-4">
          {#each block.items as item, itemIdx (itemIdx)}
            <li class="leading-relaxed">{@render renderInlines(item)}</li>
          {/each}
        </ul>
      {/if}
    {:else if block.kind === 'blockquote'}
      <blockquote class="flex flex-col gap-1.5 border-l-2 border-border pl-3 text-muted-foreground">
        {@render renderBlocks(block.blocks)}
      </blockquote>
    {:else if block.kind === 'code'}
      <pre class="overflow-x-auto rounded-md border bg-muted/50 p-2.5 font-mono text-xs"><code
          >{block.text}</code
        ></pre>
    {:else}
      <hr class="border-border" />
    {/if}
  {/each}
{/snippet}

<div class="flex flex-col gap-2.5 text-sm break-words" data-testid="ai-qa-answer">
  {@render renderBlocks(blocks)}
</div>
