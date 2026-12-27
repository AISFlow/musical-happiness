<!--
  Saving an answer of the workspace's assistant as a wiki page: its title, the wiki it goes
  in (one the reader may edit), and the page as it will read. The page is made with its body
  in one request. Where no answer to that came, another try looks for the page it may have
  made before it makes one.
-->
<script module lang="ts">
  import type { WorkspaceAiAskResult } from '$lib/state/assistant.ts';

  /** What an answer was last saved as, where nothing says whether it was: kept past its form. */
  const unanswered = new WeakMap<WorkspaceAiAskResult, { wikiId: string; title: string }>();
</script>

<script lang="ts">
  import { onDestroy, untrack } from 'svelte';

  import { sameDocNode } from '$lib/editor/same-doc.ts';
  import { validateDoc, type DocNode } from '$lib/editor/schema.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { cutText } from '$lib/logic/canvas-items.ts';
  import { PAGE_TITLE_MAX } from '$lib/logic/page-tree.ts';
  import type { Container } from '$lib/logic/wire.ts';
  import { problemLine } from '$lib/state/problem-line.ts';
  import type { WikiPage, Wikis } from '$lib/state/wiki-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import { answerLost } from './ai-problem.ts';
  import { briefingBody, citedAs, citedSources, sourcesOf } from './briefing-page.ts';
  import WorkspaceAiAnswerView from './WorkspaceAiAnswerView.svelte';

  interface Props {
    workspace: Workspace;
    answer: WorkspaceAiAskResult;
    /** What the answer was asked: the title until another is written. */
    question: string;
    /** The wikis the reader may edit; never empty. */
    wikis: readonly Container[];
    onCancel: () => void;
    onSaved: (page: WikiPage) => void;
  }

  let { workspace, answer, question, wikis, onCancel, onSaved }: Props = $props();

  const uid = $props.id();
  let title = $state(untrack(() => cutText(question.replace(/\s+/g, ' '), PAGE_TITLE_MAX)));
  let wikiId = $state(untrack(() => wikis[0]?.id ?? ''));
  let saving = $state(false);
  let problem = $state('');
  let gone = false;
  const listed = $derived(citedSources(answer));

  /**
   * The page a save whose answer was lost made after all: one of its title that says the
   * same. No time is compared, as the reader's clock is not the server's.
   */
  async function madeBefore(
    api: Wikis,
    into: string,
    title: string,
    body: DocNode,
  ): Promise<WikiPage | undefined> {
    for (const page of await api.pages(into)) {
      if (page.title !== title) continue;
      const read = await api.page(into, page.id);
      if (sameDocNode(read.body, body)) return read;
    }
    return undefined;
  }

  async function write(
    api: Wikis,
    of: WorkspaceAiAskResult,
    into: string,
    title: string,
  ): Promise<WikiPage> {
    const body = briefingBody(of, m.ai_page_references());
    const [wrong] = validateDoc(body);
    if (wrong !== undefined) throw new Error(`no body of a page: ${wrong}`);
    const before = unanswered.get(of);
    if (before?.wikiId === into && before.title === title) {
      const made = await madeBefore(api, into, title, body);
      if (made) return made;
    }
    try {
      return await api.createPage(into, { title, body });
    } catch (error) {
      if (answerLost(error)) unanswered.set(of, { wikiId: into, title });
      throw error;
    }
  }

  async function save(): Promise<void> {
    const api = workspace.backend.wiki;
    const named = title.trim();
    if (saving || !api || !wikiId || named === '') return;
    const of = answer;
    saving = true;
    problem = '';
    try {
      const page = await write(api, of, wikiId, named);
      // Of an answer that is not shown any more, the reader is taken nowhere.
      if (!gone && answer === of) onSaved(page);
    } catch (error) {
      if (!workspace.ends(error) && answer === of) {
        problem = problemLine(error, m.ai_page_not_saved);
      }
    } finally {
      saving = false;
    }
  }

  onDestroy(() => {
    gone = true;
  });
</script>

<form
  class="flex flex-col gap-3"
  data-testid="ai-page-form"
  onsubmit={(event) => {
    event.preventDefault();
    void save();
  }}
>
  <label class="grid gap-1 text-sm">
    {m.ai_page_title()}
    <Input
      bind:value={title}
      maxlength={PAGE_TITLE_MAX}
      disabled={saving}
      data-testid="ai-page-title"
    />
  </label>
  <label class="grid min-w-0 gap-1 text-sm" for="{uid}-wiki">{m.ai_page_wiki()}</label>
  <select
    id="{uid}-wiki"
    class="min-h-touch w-full min-w-0 rounded-lg border border-input-border bg-transparent px-2.5 text-base fine:md:text-sm"
    bind:value={wikiId}
    disabled={saving}
    data-testid="ai-page-wiki"
  >
    {#each wikis as wiki (wiki.id)}
      <option value={wiki.id}>{wiki.title.trim() || m.wiki_untitled()}</option>
    {/each}
  </select>
  <p class="text-xs text-muted-foreground">{m.ai_page_readers()}</p>
  <section
    class="flex flex-col gap-3 rounded-lg border bg-muted/30 p-3"
    aria-label={m.ai_page_preview()}
    data-testid="ai-page-preview"
  >
    <WorkspaceAiAnswerView markdown={answer.answerMarkdown} sources={sourcesOf(answer)} />
    {#if listed.length > 0}
      <div class="flex flex-col gap-1.5 text-sm">
        <h4 class="text-sm font-semibold">{m.ai_page_references()}</h4>
        <ol class="flex flex-col gap-1 pl-4" style="list-style-type: decimal;">
          {#each listed as source (source.index)}
            <li class="leading-relaxed">
              {citedAs(source)}{source.of === 'paper' ? ` ${source.title}` : ''}
            </li>
          {/each}
        </ol>
      </div>
    {/if}
  </section>
  {#if problem}
    <p class="text-sm text-destructive" role="alert" data-testid="ai-page-problem">
      {problem}
    </p>
  {/if}
  <div class="flex flex-wrap items-center justify-between gap-2 border-t pt-2">
    <Button
      type="button"
      variant="outline"
      size="sm"
      class="roomy:min-h-touch"
      disabled={saving}
      onclick={onCancel}
    >
      {m.shared_cancel()}
    </Button>
    <Button
      type="submit"
      size="sm"
      class="roomy:min-h-touch"
      disabled={saving || title.trim() === ''}
      aria-busy={saving ? true : undefined}
      data-testid="ai-page-submit"
    >
      {saving ? m.ai_page_saving() : m.ai_page_save()}
    </Button>
  </div>
</form>
