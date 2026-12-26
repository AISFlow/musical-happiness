<!--
  What names a page of a wiki, under it: the cards, pages and units whose body,
  or a comment on which, has a reference to it, as far as the reader may see
  them, the oldest first, each with the words around the reference; and what
  says its name without linking it (WikiMentions.svelte). A box narrows both, by
  what a text is called and by what it says around the name.

  The list is read as the page is opened, a part at a time; the words around a
  reference as its line comes into sight, or as something is typed in the box,
  which looks through them. While nothing names the page the list takes no room
  at all. A text renamed meanwhile shows its new title, and one that goes leaves
  the list (`referenceTitles`).
-->
<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import type { Attachment } from 'svelte/attachments';

  import { followedHere } from '$lib/components/menu/actions.ts';
  import type { DocNode } from '$lib/editor/schema.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { referencesIn, type TextContext } from '$lib/logic/wiki-mentions.ts';
  import { hasText } from '$lib/logic/wiki-text-match.ts';
  import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';
  import type { LinkedBlock } from '$lib/state/references.ts';
  import type { WikiStore } from '$lib/state/wiki.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import FilterField from './FilterField.svelte';
  import MatchedText from './MatchedText.svelte';
  import MentionContext from './MentionContext.svelte';
  import { PageMentions } from './page-mentions.svelte.ts';
  import { SourceTexts } from './source-texts.svelte.ts';
  import WikiMentions from './WikiMentions.svelte';

  interface Props {
    wiki: Pick<WikiStore, 'workspace' | 'wikiId' | 'page'>;
    /** The page that is named: another page is another list, made anew. */
    pageId: string;
  }

  let { wiki, pageId }: Props = $props();

  /** How many are read at a time (the server's own page). */
  const AT_ONCE = 50;
  /** From how many lines on there is a box to narrow them with. */
  const NARROWED_FROM = 2;

  const uid = $props.id();
  const workspace = $derived(wiki.workspace);
  const titles = $derived(referenceTitles(workspace));
  const title = $derived(wiki.page(pageId)?.title ?? '');
  const mentions = $derived(new PageMentions(workspace, { wikiId: wiki.wikiId, pageId }, title));
  const texts = untrack(
    () => new SourceTexts(workspace.backend, (body) => referencesIn(body, pageId)),
  );

  let query = $state('');
  let read = $state.raw<LinkedBlock[]>([]);
  /** The last page was full: there may be more. */
  let more = $state(false);
  let reading = $state(false);
  let failed = $state(false);
  let pages = 0;
  let here = true;

  async function readOn(): Promise<void> {
    if (reading) return;
    reading = true;
    failed = false;
    try {
      const found = await titles.to(pageId, { page: pages, perPage: AT_ONCE });
      if (!here) return;
      pages += 1;
      const known = new Set(read.map((linked) => linked.id));
      read = [...read, ...found.filter((linked) => !known.has(linked.id))];
      more = found.length === AT_ONCE;
      if (query.trim() !== '') lookThrough();
    } catch {
      // Told where a list is shown already; a page is read without what names it.
      failed = true;
    } finally {
      reading = false;
    }
  }

  onMount(() => {
    void readOn();
    return () => {
      here = false;
      texts.close();
    };
  });
  $effect(() => {
    const shown = mentions;
    return () => {
      shown.close();
    };
  });

  interface Row {
    linked: LinkedBlock;
    name: string;
    /** The words around each reference to the page; none known, or none in its body. */
    contexts: readonly TextContext[];
    /** What is said in the place of them. */
    note: string | undefined;
  }

  /** What is listed, as it is called now; what the reader may see no longer is left out. */
  const rows = $derived(
    read.flatMap((linked): Row[] => {
      const now = titles.of(linked.id);
      if (now === null) return [];
      const as = now ?? linked;
      const told = texts.of(linked.id);
      const known = told === undefined || told === 'failed' ? undefined : told;
      const contexts = known?.contexts ?? [];
      const elsewhere = known?.embedded ? m.wiki_backlink_embedded() : m.wiki_backlink_comment();
      const note = told === 'failed' ? m.wiki_backlink_unread() : known ? elsewhere : undefined;
      const name = as.title || m.editor_reference_untitled();
      return [{ linked: as, name, contexts, note: contexts.length > 0 ? undefined : note }];
    }),
  );
  const said = ({ before, after }: TextContext): boolean => hasText(before + title + after, query);
  const shown = $derived(
    rows.filter(({ name, contexts }) => hasText(name, query) || contexts.some(said)),
  );
  const narrowed = $derived(query.trim() !== '');
  const offersFilter = $derived(
    narrowed || rows.length + (mentions.open ? (mentions.found?.length ?? 0) : 0) >= NARROWED_FROM,
  );

  function lookThrough(): void {
    for (const linked of read) texts.want(linked);
  }

  function look(typed: string): void {
    query = typed;
    if (typed.trim() !== '') lookThrough();
  }

  /** A text a mention was linked in names the page now, and is listed with the others. */
  function onlinked(source: LinkedBlock, body: DocNode | null | undefined): void {
    if (body !== undefined) texts.hold(source, body);
    if (!read.some((each) => each.id === source.id)) read = [...read, source];
  }

  /** Reads the text of a line as it comes into sight; at once where that cannot be told. */
  const whenSeen =
    (linked: LinkedBlock): Attachment =>
    (line) => {
      if (typeof IntersectionObserver === 'undefined') {
        texts.want(linked);
        return undefined;
      }
      const observer = new IntersectionObserver((seen) => {
        if (!seen.some((entry) => entry.isIntersecting)) return;
        observer.disconnect();
        texts.want(linked);
      });
      observer.observe(line);
      return () => {
        observer.disconnect();
      };
    };
</script>

{#if rows.length > 0 || mentions.offered}
  <!-- On paper there is what names the page, and nothing at all where that is nothing. -->
  <div
    class="backlinks"
    data-testid="wiki-backlinks"
    data-print-hide={rows.length === 0 ? '' : undefined}
  >
    {#if offersFilter}
      <div data-print-hide>
        <FilterField
          bind:value={() => query, look}
          label={m.wiki_backlinks_filter()}
          count={`${shown.length} / ${rows.length}`}
          testId="backlinks-filter"
        />
      </div>
    {/if}
    {#if rows.length > 0}
      <section
        aria-labelledby="{uid}-heading"
        class="flex flex-col gap-2"
        data-testid="card-backlinks"
      >
        <h2 id="{uid}-heading" class="font-semibold">
          {m.page_backlinks()}
          <span class="font-normal text-muted-foreground">{rows.length}{more ? '+' : ''}</span>
        </h2>
        <ul class="flex flex-col gap-1">
          {#each shown as { linked, name, contexts, note } (linked.id)}
            {@const href = titles.places?.href(linked)}
            {@const context = contexts.find(said) ?? contexts[0]}
            <li class="row" data-backlink={linked.id} {@attach whenSeen(linked)}>
              {#snippet named()}{#if linked.icon}<span aria-hidden="true">
                    {linked.icon}
                  </span>{/if}<MatchedText text={name} {query} />{/snippet}
              {#if href}
                <a
                  {href}
                  class="title"
                  onclick={(event: MouseEvent) => {
                    if (!followedHere(event)) return;
                    event.preventDefault();
                    titles.places?.open(linked);
                  }}
                >
                  {@render named()}
                </a>
              {:else}
                <span class="title">{@render named()}</span>
              {/if}
              {#if context}
                <MentionContext
                  before={context.before}
                  name={title || m.wiki_page_untitled()}
                  after={context.after}
                  more={contexts.length > 1
                    ? m.wiki_mentions_more({ count: contexts.length - 1 })
                    : undefined}
                />
              {:else if note}
                <p class="note">{note}</p>
              {/if}
            </li>
          {:else}
            <li class="note">{m.wiki_filter_none()}</li>
          {/each}
        </ul>
        {#if more}
          <Button
            variant="ghost"
            class="self-start roomy:min-h-touch"
            aria-disabled={reading}
            onclick={() => void readOn()}
          >
            {m.card_backlinks_more()}
          </Button>
        {/if}
        {#if failed}<p role="alert" class="note">{m.wiki_backlinks_failed()}</p>{/if}
      </section>
    {/if}
    <WikiMentions {mentions} {query} places={titles.places} {onlinked} />
  </div>
{/if}

<style>
  /* Its own rules, not the utilities': the boot's style sheet stays as it is. */
  .backlinks {
    display: flex;
    min-width: 0;
    flex-direction: column;
    gap: 1rem;
    border-block-start: 1px solid var(--border);
    padding-block-start: 1.25rem;
  }
  .row {
    min-width: 0;
    border-radius: var(--radius-md);
    padding: 0.25rem 0.5rem;
  }
  .row:hover {
    background: color-mix(in oklch, var(--muted) 50%, transparent);
  }
  .title {
    display: block;
    overflow: hidden;
    font-weight: 500;
    line-height: 1.75rem;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  a.title:hover {
    text-decoration: underline;
    text-underline-offset: 2px;
  }
  .note {
    margin: 0;
    padding-block-end: 0.125rem;
    font-size: 0.8125rem;
    color: var(--muted-foreground);
  }
  /* A finger's room, for a finger and for the reader who chose it. */
  :global([data-density='comfortable']) .title {
    line-height: 2.75rem;
  }
  @media (pointer: coarse) {
    .title {
      line-height: 2.75rem;
    }
  }
</style>
