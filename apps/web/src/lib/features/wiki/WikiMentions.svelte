<!--
  The texts that say a page's name, or another name of it, without linking it,
  each with the words around it: fifty at most, the one changed last first, of
  what the reader reads; never a diary's. Closed until the reader opens it.

  "Link" puts a reference in the place of the mention shown, "Link all" of each
  one, where a page or a unit says the name more than once. Code,
  links, and what is a part of a longer name are left as they are, and a text
  that says it in no other way has no button, and says why, around the words
  that are in the way. In a card the server links what it finds first, so one
  whose first mention is in the way has no button either.
-->
<script lang="ts">
  import ChevronRightIcon from '@lucide/svelte/icons/chevron-right';
  import { tick } from 'svelte';

  import { followedHere } from '$lib/components/menu/actions.ts';
  import type { DocNode } from '$lib/editor/schema.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { findMention } from '$lib/logic/title-links.ts';
  import type { TextContext } from '$lib/logic/wiki-mentions.ts';
  import { hasText } from '$lib/logic/wiki-text-match.ts';
  import type { UnlinkedMention } from '$lib/state/knowledge-types.ts';
  import type { ReferencePlaces } from '$lib/state/reference-titles.svelte.ts';
  import type { LinkedBlock } from '$lib/state/references.ts';
  import { Button } from '$lib/ui/button/index.js';

  import MatchedText from './MatchedText.svelte';
  import MentionContext from './MentionContext.svelte';
  import type { PageMentions } from './page-mentions.svelte.ts';

  interface Props {
    mentions: PageMentions;
    /** What the list is narrowed to: a text called so, or that says it around the name. */
    query: string;
    places: ReferencePlaces | undefined;
    /** A mention made a reference: the text that now names the page, and its body if it is known. */
    onlinked: (source: LinkedBlock, body: DocNode | null | undefined) => void;
  }

  let { mentions, query, places, onlinked }: Props = $props();

  const uid = $props.id();
  let opener = $state<HTMLElement | null>(null);

  interface Row {
    mention: UnlinkedMention;
    source: LinkedBlock;
    title: string;
    contexts: readonly TextContext[];
    /** How many of them may be linked at once; one until the text is read. */
    links: number;
    /** The text is still being read: what a press would link is not shown yet. */
    unread: boolean;
  }

  const CONTAINERS = { card: 'board', page: 'wiki', unit: 'course' } as const;

  /** The words the server found the name among, until the text itself is read. */
  function toldBy({ snippet, matchedTerm }: UnlinkedMention): TextContext {
    const [from, to] = findMention(snippet, matchedTerm) ?? [snippet.length, snippet.length];
    return {
      before: snippet.slice(0, from),
      matched: snippet.slice(from, to),
      after: snippet.slice(to),
    };
  }

  const rows = $derived(
    (mentions.found ?? []).map((mention): Row => {
      const read = mentions.texts.of(mention.sourceId);
      const known = read === undefined || read === 'failed' ? undefined : read;
      return {
        mention,
        source: {
          id: mention.sourceId,
          kind: mention.sourceKind,
          title: mention.sourceTitle,
          icon: '',
          containerId: mention.containerId,
          containerKind: CONTAINERS[mention.sourceKind],
        },
        title: mention.sourceTitle || m.editor_reference_untitled(),
        contexts: known && known.contexts.length > 0 ? known.contexts : [toldBy(mention)],
        links: known ? known.links : 1,
        unread: read === undefined,
      };
    }),
  );
  const said = ({ before, matched, after }: TextContext): boolean =>
    hasText(before + matched + after, query);
  const shown = $derived(
    rows.filter(
      ({ title, mention, contexts }) =>
        hasText(title, query) || hasText(mention.containerTitle, query) || contexts.some(said),
    ),
  );

  async function link({ mention, source }: Row, which: number | 'all'): Promise<void> {
    const done = await mentions.link(mention, which);
    if (done) onlinked(source, done.body);
    await tick();
    // The button that was pressed went with its row.
    if (document.activeElement === document.body) opener?.focus();
  }
</script>

{#if mentions.offered}
  <section class="mentions" data-testid="unlinked-mentions" data-print-hide>
    <Button
      bind:ref={opener}
      variant="ghost"
      size="sm"
      class="self-start text-muted-foreground hover:text-foreground roomy:min-h-touch"
      aria-expanded={mentions.open}
      aria-controls="{uid}-list"
      onclick={() => void mentions.toggle()}
    >
      <ChevronRightIcon
        class={['size-3.5 transition-transform', mentions.open && 'rotate-90']}
        aria-hidden="true"
      />
      {m.knowledge_unlinked_mentions()}
      {#if mentions.found}
        <span class="font-normal text-muted-foreground">
          {query.trim() === '' ? rows.length : `${shown.length} / ${rows.length}`}
        </span>
      {/if}
    </Button>
    {#if mentions.open}
      <ul id="{uid}-list" class="list">
        {#each shown as row (row.mention.sourceId)}
          {@const { mention, title, contexts, links, unread, source } = row}
          {@const at = mention.sourceKind === 'card' ? 0 : Math.max(0, contexts.findIndex(said))}
          {@const context = contexts[at]}
          {@const href = places?.href(source)}
          {@const busy = mentions.linking !== undefined}
          <li class="row" data-mention={mention.sourceId}>
            <div class="text">
              {#if href}
                <a
                  {href}
                  class="title"
                  onclick={(event: MouseEvent) => {
                    if (!followedHere(event)) return;
                    event.preventDefault();
                    places?.open(source);
                  }}
                >
                  <MatchedText text={title} {query} />
                </a>
              {:else}
                <span class="title"><MatchedText text={title} {query} /></span>
              {/if}
              <span class="where">{mention.containerTitle}</span>
              {#if context}
                <MentionContext
                  before={context.before}
                  name={context.matched}
                  after={context.after}
                  more={contexts.length > 1
                    ? m.wiki_mentions_more({ count: contexts.length - 1 })
                    : undefined}
                />
              {/if}
              {#if links === 0}
                <span class="where" data-testid="mention-kept">{m.wiki_mention_kept()}</span>
              {/if}
            </div>
            {#if links > 0}
              <div class="buttons">
                <Button
                  variant="outline"
                  size="sm"
                  class={['roomy:min-h-touch', unread && 'aria-disabled:opacity-50']}
                  aria-label={m.wiki_mention_link_in({ title })}
                  aria-disabled={busy || unread}
                  onclick={() => void link(row, at)}
                >
                  {m.knowledge_mention_link()}
                </Button>
                {#if links > 1}
                  <Button
                    variant="outline"
                    size="sm"
                    class="roomy:min-h-touch"
                    data-testid="mention-link-all"
                    aria-label={m.wiki_mention_link_all_in({ count: links, title })}
                    aria-disabled={busy}
                    onclick={() => void link(row, 'all')}
                  >
                    {m.wiki_mention_link_all({ count: links })}
                  </Button>
                {/if}
              </div>
            {/if}
          </li>
        {:else}
          {#if mentions.found}
            <li class="where">
              {rows.length === 0 ? m.knowledge_unlinked_none() : m.wiki_filter_none()}
            </li>
          {/if}
        {/each}
      </ul>
      {#if mentions.problem}
        <p role="alert" class="px-2 text-sm text-destructive">{mentions.problem}</p>
      {/if}
    {/if}
    <p class="sr-only" role="status" data-testid="mentions-said">{mentions.said}</p>
  </section>
{/if}

<style>
  /* Its own rules, not the utilities': the boot's style sheet stays as it is. */
  .mentions {
    display: flex;
    min-width: 0;
    flex-direction: column;
    gap: 0.5rem;
  }
  .list {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .row {
    display: flex;
    min-width: 0;
    flex-wrap: wrap;
    align-items: flex-start;
    gap: 0.5rem;
    border-radius: var(--radius-md);
    padding: 0.375rem 0.5rem;
  }
  .row:hover {
    background: color-mix(in oklch, var(--muted) 50%, transparent);
  }
  .text {
    display: flex;
    min-width: min(100%, 14rem);
    flex: 1 1 14rem;
    flex-direction: column;
    gap: 0.125rem;
  }
  .title {
    max-width: 100%;
    overflow: hidden;
    align-self: flex-start;
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  a.title:hover {
    text-decoration: underline;
    text-underline-offset: 2px;
  }
  .where {
    font-size: 0.8125rem;
    color: var(--muted-foreground);
  }
  .list > .where {
    padding: 0.25rem 0.5rem;
  }
  .buttons {
    display: flex;
    flex: none;
    flex-wrap: wrap;
    gap: 0.375rem;
  }
  /* A finger's room, for a finger and for the reader who chose it. */
  :global([data-density='comfortable']) a.title {
    line-height: 2.75rem;
  }
  @media (pointer: coarse) {
    a.title {
      min-height: 2.75rem;
      line-height: 2.75rem;
    }
    .buttons :global(button) {
      min-height: 2.75rem;
    }
  }
</style>
