<!--
  Saving an answer of the workspace's assistant as a wiki page: its title, the wiki it goes
  in (one the reader may edit), and the page as it will read. The page is made first and
  its body written into it: where the body fails, another try writes into the same page
  (`made`), unless something was written into it meanwhile.
-->
<script lang="ts">
  import { onDestroy, untrack } from 'svelte';

  import { validateDoc } from '$lib/editor/schema.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { cutText } from '$lib/logic/canvas-items.ts';
  import { PAGE_TITLE_MAX } from '$lib/logic/page-tree.ts';
  import type { Container } from '$lib/logic/wire.ts';
  import type { WorkspaceAiAskResult } from '$lib/state/assistant.ts';
  import { problemLine } from '$lib/state/problem-line.ts';
  import { isBackendError } from '$lib/state/problems.ts';
  import type { WikiPage, Wikis } from '$lib/state/wiki-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import { briefingBody, citedAs, citedSources, sourcesOf } from './briefing-page.ts';
  import WorkspaceAiAnswerView from './WorkspaceAiAnswerView.svelte';

  interface Props {
    workspace: Workspace;
    answer: WorkspaceAiAskResult;
    /** What the answer was asked: the title until another is written. */
    question: string;
    /** The wikis the reader may edit; never empty. */
    wikis: readonly Container[];
    /** The page, once it is made and while its body may not be in it. */
    made?: WikiPage | undefined;
    onCancel: () => void;
    onSaved: (page: WikiPage) => void;
  }

  let {
    workspace,
    answer,
    question,
    wikis,
    made = $bindable(),
    onCancel,
    onSaved,
  }: Props = $props();

  const uid = $props.id();
  let title = $state(untrack(() => cutText(question.replace(/\s+/g, ' '), PAGE_TITLE_MAX)));
  let wikiId = $state(untrack(() => made?.wikiId ?? wikis[0]?.id ?? ''));
  let saving = $state(false);
  let problem = $state('');
  let gone = false;
  const listed = $derived(citedSources(answer));

  /**
   * The page of the answer. A page made by a try before is read again: with a body, the
   * answer of that try was lost or somebody wrote in it, and it is left as it is.
   */
  async function write(api: Wikis, named: string): Promise<WikiPage> {
    const body = briefingBody(answer, m.ai_page_references());
    const [wrong] = validateDoc(body);
    // Found before the page is made: no page is left without its body for it.
    if (wrong !== undefined) throw new Error(`no body of a page: ${wrong}`);
    if (made) {
      const now = await api.page(made.wikiId, made.id);
      if (now.body?.content?.some((block) => block.content?.length)) return now;
      made = now;
    }
    made ??= await api.createPage(wikiId, { title: named });
    return api.patchPage(made.wikiId, made.id, { title: named, body, readAt: made.updatedAt });
  }

  async function save(): Promise<void> {
    const api = workspace.backend.wiki;
    const named = title.trim();
    if (saving || !api || !wikiId || named === '') return;
    saving = true;
    problem = '';
    try {
      const page = await write(api, named);
      if (!gone) onSaved(page);
    } catch (error) {
      // Deleted meanwhile: another try makes another.
      if (isBackendError(error) && error.status === 404) made = undefined;
      if (!workspace.ends(error)) {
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
    disabled={saving || made !== undefined}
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
      {#if made}{m.ai_page_body_missing()}{/if}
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
