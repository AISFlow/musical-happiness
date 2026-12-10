<!--
  What a question of the notes in a body finds (editor/note-query.ts): the
  pages of the reader's wikis with a tag under its `tagPrefix` and whose
  properties answer its filters, in its order, as a table of their titles,
  wikis, tags and the properties they have. Asked again a moment after its
  text last changed; what was found stays until the next answer. Where the
  body can be written, its tag and its order are changed here too, which
  writes the block's text anew (`rewrite`).
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { NoteQuery, NoteRow, NotesFound, PageProperty } from '$lib/state/knowledge-types.ts';
  import { problemLine } from '$lib/state/problem-line.ts';
  import { isBackendError } from '$lib/state/problems.ts';

  import { parseNoteQuery, type NoteQuestions } from './note-query-host.ts';

  interface Props {
    questions: NoteQuestions;
    /** The block's text: the question, in JSON. */
    source: string;
    editable: boolean;
    /** Writes the block's text anew; none where it cannot be written. */
    rewrite?: ((source: string) => void) | undefined;
  }

  let { questions, source, editable, rewrite }: Props = $props();

  const uid = $props.id();
  /** How long after its text last changed a question is asked. */
  const WAIT_MS = 300;
  /** The most properties the table shows a column of. */
  const COLUMNS = 3;

  const parsed = $derived(parseNoteQuery(source));
  let found = $state.raw<NotesFound>();
  let problem = $state('');

  $effect(() => {
    if (!parsed.ok) return;
    const query = parsed.query;
    const asking = new AbortController();
    const timer = setTimeout(() => {
      questions.ask(query, asking.signal).then(
        (answer) => {
          if (asking.signal.aborted) return;
          found = answer;
          problem = '';
        },
        (error: unknown) => {
          if (asking.signal.aborted) return;
          // Only a question the server refused (400) is the query's to check.
          problem =
            isBackendError(error) && error.status === 400
              ? m.knowledge_note_query_failed()
              : problemLine(error, m.knowledge_note_query_unavailable);
        },
      );
    }, WAIT_MS);
    return () => {
      clearTimeout(timer);
      asking.abort();
    };
  });

  const propertySort = $derived(
    parsed.ok &&
      typeof parsed.query.sortBy === 'string' &&
      parsed.query.sortBy.startsWith('property:')
      ? parsed.query.sortBy
      : undefined,
  );

  /** The names of the properties the pages found have, those the question names first. */
  const columns = $derived.by(() => {
    const filterKeys =
      parsed.ok && Array.isArray(parsed.query.propertyFilters)
        ? parsed.query.propertyFilters.flatMap((filter: unknown) => {
            if (!filter || typeof filter !== 'object') return [];
            const key = (filter as { key?: unknown }).key;
            return typeof key === 'string' && key !== '' ? [key] : [];
          })
        : [];
    const named = [
      ...filterKeys,
      ...(propertySort ? [propertySort.slice('property:'.length)] : []),
    ];
    const all = [
      ...named,
      ...(found?.notes ?? []).flatMap((row) => row.properties.map((p) => p.key)),
    ];
    return once(all).slice(0, COLUMNS);
  });

  function valueOf(row: NoteRow, key: string): string {
    const property: PageProperty | undefined = row.properties.find(
      (each) => each.key.toLowerCase() === key.toLowerCase(),
    );
    if (!property) return '';
    if (property.type === 'checkbox') return property.value === true ? '✓' : '✗';
    return String(property.value);
  }

  /** Each name once, whatever the case of its letters, in the order first given. */
  function once(keys: string[]): string[] {
    return keys.filter(
      (key, at) => keys.findIndex((other) => other.toLowerCase() === key.toLowerCase()) === at,
    );
  }

  function changed(patch: Partial<NoteQuery>): void {
    if (!rewrite || !parsed.ok) return;
    rewrite(JSON.stringify({ ...parsed.query, ...patch }, null, 2));
  }

  const SORTS: readonly string[] = ['updated_at', 'created_at', 'title'];

  function sorted(value: string): void {
    if (SORTS.includes(value) || value.startsWith('property:')) {
      changed({ sortBy: value as NoteQuery['sortBy'] });
    }
  }

  function open(event: MouseEvent, row: NoteRow): void {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }
    event.preventDefault();
    questions.open(row);
  }

  const fieldClass =
    'h-8 max-w-full min-w-0 rounded-lg border border-input-border bg-transparent px-1.5 text-base text-foreground outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 disabled:opacity-50 dark:bg-input/30 fine:md:text-sm';
</script>

<section
  class="flex flex-col gap-2 rounded-md border px-2 py-2 text-sm"
  aria-labelledby="{uid}-heading"
  data-testid="note-query"
  contenteditable="false"
>
  <div class="flex flex-wrap items-center gap-2">
    <h3 id="{uid}-heading" class="font-semibold">{m.knowledge_note_query()}</h3>
    {#if found}
      <span class="text-muted-foreground" data-testid="note-query-count">
        {found.truncated
          ? m.knowledge_note_query_more({ count: found.notes.length })
          : m.knowledge_note_query_count({ count: found.notes.length })}
      </span>
    {/if}
  </div>
  {#if editable && rewrite && parsed.ok}
    <div class="flex flex-wrap items-center gap-2" data-print-hide>
      <label class="flex items-center gap-1">
        <span class="text-muted-foreground">{m.knowledge_tags()}</span>
        <input
          class={fieldClass}
          value={typeof parsed.query.tagPrefix === 'string' ? parsed.query.tagPrefix : ''}
          data-testid="note-query-tag"
          onchange={(event) => {
            changed({ tagPrefix: event.currentTarget.value.trim() });
          }}
        />
      </label>
      <label class="flex items-center gap-1">
        <span class="text-muted-foreground">{m.knowledge_note_query_sort()}</span>
        <select
          class="{fieldClass} pr-8"
          value={typeof parsed.query.sortBy === 'string' ? parsed.query.sortBy : 'updated_at'}
          onchange={(event) => {
            sorted(event.currentTarget.value);
          }}
        >
          <option value="updated_at">{m.knowledge_sort_updated()}</option>
          <option value="created_at">{m.knowledge_sort_created()}</option>
          <option value="title">{m.knowledge_sort_title()}</option>
          {#if propertySort}
            <option value={propertySort}>
              {propertySort.slice('property:'.length)}
            </option>
          {/if}
        </select>
      </label>
    </div>
  {/if}
  {#if !parsed.ok}
    <p role="alert" class="text-destructive">
      {m.knowledge_note_query_unread({ problem: parsed.problem })}
    </p>
  {:else if problem}
    <p role="alert" class="text-destructive">{problem}</p>
  {/if}
  {#if found && found.notes.length > 0}
    <div class="overflow-x-auto">
      <table class="w-full text-left">
        <thead class="text-muted-foreground">
          <tr>
            <th scope="col" class="px-2 py-1 font-normal">{m.knowledge_note_query_title()}</th>
            <th scope="col" class="px-2 py-1 font-normal">{m.knowledge_note_query_wiki()}</th>
            <th scope="col" class="px-2 py-1 font-normal">{m.knowledge_tags()}</th>
            {#each columns as key (key)}
              <th scope="col" class="px-2 py-1 font-normal">{key}</th>
            {/each}
          </tr>
        </thead>
        <tbody>
          {#each found.notes as row (row.id)}
            {@const href = questions.href(row)}
            <tr class="border-t" data-note={row.id}>
              <td class="px-2 py-1">
                {#if href}
                  <a
                    {href}
                    class="underline-offset-2 hover:underline"
                    onclick={(event) => {
                      open(event, row);
                    }}
                  >
                    {#if row.icon}<span aria-hidden="true">{row.icon} </span>{/if}{row.title ||
                      m.editor_reference_untitled()}
                  </a>
                {:else}
                  {row.title || m.editor_reference_untitled()}
                {/if}
              </td>
              <td class="px-2 py-1 text-muted-foreground">{row.containerTitle}</td>
              <td class="px-2 py-1">{row.tags.map((tag) => `#${tag}`).join(' ')}</td>
              {#each columns as key (key)}
                <td class="px-2 py-1">{valueOf(row, key)}</td>
              {/each}
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {:else if found}
    <p class="text-muted-foreground">{m.knowledge_note_query_none()}</p>
  {/if}
</section>
