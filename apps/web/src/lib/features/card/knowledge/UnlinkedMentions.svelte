<!--
  The texts that say a card's, a page's or a unit's name, or another name of a
  page, without linking it (`getUnlinkedMentions`): fifty at most, the one
  changed last first, of what the reader reads; never a diary's. Closed until
  the reader opens it, which is when they are read. "Link" makes the first
  mention in that text a reference to it (`linkUnlinkedMention`), written as
  its editor would write it; the text then names it, and leaves this list
  for the one above it (`onlinked`).
-->
<script lang="ts">
  import ChevronRightIcon from '@lucide/svelte/icons/chevron-right';
  import { onMount } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { findMention } from '$lib/logic/title-links.ts';
  import type { UnlinkedMention } from '$lib/state/knowledge-types.ts';
  import { problemLine } from '$lib/state/problem-line.ts';
  import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';
  import type { LinkedBlock } from '$lib/state/references.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    workspace: Workspace;
    blockId: string;
    /** Target kind; cards have no aliases, while pages can match aliases even when untitled. */
    kind?: 'card' | 'page' | 'unit';
    /** Live title when already known by the caller; suppresses blank-title cards without title lookup. */
    title?: string | undefined;
    /** A mention made a reference: the text that now names it. */
    onlinked?: (linked: LinkedBlock) => void;
  }

  let { workspace, blockId, kind = 'card', title, onlinked }: Props = $props();

  const uid = $props.id();
  const knowledge = $derived(workspace.backend.knowledge);
  const titles = $derived(referenceTitles(workspace));
  const normalizedTitle = $derived(title?.trim() ?? '');
  const blankCardTitle = $derived(kind === 'card' && title !== undefined && normalizedTitle === '');

  let open = $state(false);
  let found = $state.raw<UnlinkedMention[]>();
  let reading = false;
  let linking = $state<string>();
  let problem = $state('');
  let here = true;
  let generation = 0;
  let seenScope: { blockId: string; title: string | undefined } | undefined;

  onMount(() => () => {
    here = false;
  });

  // Renaming a card (or switching target block) invalidates cached and in-flight mentions.
  $effect.pre(() => {
    const nextBlockId = blockId;
    const nextTitle = kind === 'card' ? normalizedTitle : undefined;
    if (
      seenScope !== undefined &&
      (seenScope.blockId !== nextBlockId || seenScope.title !== nextTitle)
    ) {
      generation += 1;
      found = undefined;
      open = false;
      reading = false;
      problem = '';
      linking = undefined;
    }
    seenScope = { blockId: nextBlockId, title: nextTitle };
  });

  async function toggle(): Promise<void> {
    open = !open;
    if (!open || found || reading || !knowledge) return;
    const reqGen = ++generation;
    reading = true;
    problem = '';
    try {
      const mentions = await knowledge.unlinkedMentions(workspace.info?.id ?? '', blockId);
      if (here && reqGen === generation) found = mentions;
    } catch (error) {
      if (here && reqGen === generation) problem = problemLine(error, m.knowledge_unlinked_failed);
    } finally {
      if (here && reqGen === generation) reading = false;
    }
  }

  function asLinked(mention: UnlinkedMention): LinkedBlock {
    const containerKind =
      mention.sourceKind === 'page' ? 'wiki' : mention.sourceKind === 'unit' ? 'course' : 'board';
    return {
      id: mention.sourceId,
      kind: mention.sourceKind,
      title: mention.sourceTitle,
      icon: '',
      containerId: mention.containerId,
      containerKind,
    };
  }

  /** The snippet, its mention apart. */
  function parts(mention: UnlinkedMention): [string, string, string] {
    const span = findMention(mention.snippet, mention.matchedTerm);
    if (!span) return [mention.snippet, '', ''];
    return [
      mention.snippet.slice(0, span[0]),
      mention.snippet.slice(span[0], span[1]),
      mention.snippet.slice(span[1]),
    ];
  }

  async function link(mention: UnlinkedMention): Promise<void> {
    if (!knowledge || linking) return;
    const reqGen = generation;
    const targetBlockId = blockId;
    linking = mention.sourceId;
    problem = '';
    try {
      const linked = await knowledge.linkMention(
        workspace.info?.id ?? '',
        targetBlockId,
        mention.sourceId,
        mention.matchedTerm,
      );
      if (!here) return;
      if (reqGen === generation) {
        found = found?.filter((each) => each.sourceId !== mention.sourceId);
      }
      if (blockId === targetBlockId) onlinked?.(linked);
    } catch (error) {
      if (here && reqGen === generation) {
        problem = problemLine(error, m.knowledge_mention_not_linked);
      }
    } finally {
      if (here && reqGen === generation) linking = undefined;
    }
  }
</script>

{#if knowledge && !blankCardTitle}
  <section class="flex flex-col gap-2" data-testid="unlinked-mentions" data-print-hide>
    <Button
      variant="ghost"
      size="sm"
      class="self-start text-muted-foreground hover:text-foreground roomy:min-h-touch"
      aria-expanded={open}
      aria-controls="{uid}-list"
      onclick={() => void toggle()}
    >
      <ChevronRightIcon
        class={['size-3.5 transition-transform', open && 'rotate-90']}
        aria-hidden="true"
      />
      {m.knowledge_unlinked_mentions()}
      {#if found}<span class="font-normal text-muted-foreground">{found.length}</span>{/if}
    </Button>
    {#if open}
      <ul id="{uid}-list" class="flex flex-col gap-1">
        {#each found ?? [] as mention (mention.sourceId)}
          {@const linked = asLinked(mention)}
          {@const href = titles.places?.href(linked)}
          {@const [before, term, after] = parts(mention)}
          <li class="flex min-w-0 items-start gap-2 px-2 py-1" data-mention={mention.sourceId}>
            <div class="flex min-w-0 flex-1 flex-col">
              {#if href}
                <a
                  {href}
                  class="truncate font-semibold underline-offset-2 hover:underline"
                  onclick={(event) => {
                    if (
                      event.button !== 0 ||
                      event.metaKey ||
                      event.ctrlKey ||
                      event.shiftKey ||
                      event.altKey
                    ) {
                      return;
                    }
                    event.preventDefault();
                    titles.places?.open(linked);
                  }}
                >
                  {mention.sourceTitle || m.editor_reference_untitled()}
                </a>
              {:else}
                <span class="truncate font-semibold">
                  {mention.sourceTitle || m.editor_reference_untitled()}
                </span>
              {/if}
              <span class="text-sm text-muted-foreground">{mention.containerTitle}</span>
              <span class="text-sm">
                {before}<strong class="font-semibold">{term}</strong>{after}
              </span>
            </div>
            <Button
              variant="outline"
              size="sm"
              class="shrink-0 roomy:min-h-touch"
              aria-disabled={linking !== undefined}
              onclick={() => void link(mention)}
            >
              {m.knowledge_mention_link()}
            </Button>
          </li>
        {:else}
          {#if found}
            <li class="px-2 py-1 text-sm text-muted-foreground">{m.knowledge_unlinked_none()}</li>
          {/if}
        {/each}
      </ul>
      {#if problem}
        <p role="alert" class="px-2 text-sm text-destructive">{problem}</p>
      {/if}
    {/if}
  </section>
{/if}
