<!--
  Expandable numbered source cards (`<ol>`) for workspace AI Q&A citations.
  Each card exposes `aria-expanded` / `aria-controls` for its bounded excerpt and
  a 1-click link to jump straight to the cited board card, wiki page, or course unit.
-->
<script lang="ts">
  import ChevronDownIcon from '@lucide/svelte/icons/chevron-down';
  import ExternalLinkIcon from '@lucide/svelte/icons/external-link';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { WorkspaceAiCitation, WorkspaceAiKind } from '$lib/state/assistant.ts';

  interface Props {
    uid: string;
    citations: readonly WorkspaceAiCitation[];
    activeCitation: number | undefined;
    expandedSources: Readonly<Record<number, boolean>>;
    hrefOf: (citation: WorkspaceAiCitation) => string;
    onToggle: (index: number) => void;
    onJump: (citation: WorkspaceAiCitation) => void;
  }

  let { uid, citations, activeCitation, expandedSources, hrefOf, onToggle, onJump }: Props =
    $props();

  const KIND_LABELS: Record<WorkspaceAiKind, () => string> = {
    board: m.ai_qa_kind_board,
    wiki: m.ai_qa_kind_wiki,
    course: m.ai_qa_kind_course,
  };
</script>

<section class="flex flex-col gap-1.5" aria-label={m.ai_qa_sources({ count: citations.length })}>
  <h3 class="text-xs font-medium text-muted-foreground">
    {m.ai_qa_sources({ count: citations.length })}
  </h3>
  <ol class="flex flex-col gap-1.5" data-testid="workspace-ai-sources">
    {#each citations as citation (citation.index)}
      {@const expanded = Boolean(expandedSources[citation.index])}
      {@const highlighted = activeCitation === citation.index}
      {@const bodyId = `${uid}-excerpt-${citation.index}`}
      <li
        id="{uid}-source-{citation.index}"
        data-testid="ai-qa-source-{citation.index}"
        class={[
          'rounded-lg border p-2.5 text-sm transition-colors',
          highlighted ? 'border-primary bg-primary/10' : 'border-border bg-background',
        ]}
      >
        <div class="flex items-start justify-between gap-2">
          <button
            type="button"
            title={m.ai_qa_source_toggle()}
            aria-expanded={expanded}
            aria-controls={bodyId}
            class="flex min-w-0 flex-1 items-start gap-2 text-left outline-none focus-visible:ring-2 focus-visible:ring-ring"
            onclick={() => {
              onToggle(citation.index);
            }}
          >
            <span
              class="mt-0.5 inline-flex shrink-0 items-center rounded border bg-muted px-1.5 py-0.5 text-xs font-medium tabular-nums"
            >
              [{citation.index}]
            </span>
            <span class="min-w-0 flex-1">
              <span class="block truncate font-medium">{citation.title}</span>
              <span class="block truncate text-xs text-muted-foreground">
                {KIND_LABELS[citation.containerKind]()}{citation.containerTitle
                  ? ` · ${citation.containerTitle}`
                  : ''}
              </span>
            </span>
            <ChevronDownIcon
              class={[
                'mt-1 size-4 shrink-0 text-muted-foreground transition-transform',
                expanded && 'rotate-180',
              ]}
              aria-hidden="true"
            />
          </button>
          <a
            href={hrefOf(citation)}
            data-testid="ai-qa-jump-{citation.index}"
            class="inline-flex shrink-0 items-center gap-1 rounded-md border px-2 py-1 text-xs font-medium hover:bg-muted roomy:min-h-touch"
            onclick={(event) => {
              if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
              event.preventDefault();
              onJump(citation);
            }}
          >
            <span>{m.ai_qa_source_jump()}</span>
            <ExternalLinkIcon class="size-3" aria-hidden="true" />
          </a>
        </div>
        {#if expanded}
          <p
            id={bodyId}
            class="mt-2 border-t pt-2 text-xs leading-relaxed text-muted-foreground"
            data-testid="ai-qa-excerpt-{citation.index}"
          >
            {citation.excerpt}
          </p>
        {/if}
      </li>
    {/each}
  </ol>
</section>
