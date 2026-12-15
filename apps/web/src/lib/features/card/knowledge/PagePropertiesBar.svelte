<!--
  A page's front matter, under its title, as a vault's note has it: its tags,
  the other names a link by title finds it by, and its properties, each of a
  kind (a text, a number, a day, yes or no, an option, an address). Read when
  the page is drawn; while it has none and the reader may not write it, this
  takes no room. An editor of the wiki changes it here, whole, and is shown
  what the server kept (names trimmed, `#` taken from a tag, the second of
  two the same left out) or what it refused.
-->
<script lang="ts">
  import { onMount } from 'svelte';

  import { isAllowedHref } from '$lib/editor/schema.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    PROPERTIES_MAX,
    PROPERTY_KINDS,
    type PageFrontmatter,
    type PageProperty,
    type PropertyKind,
  } from '$lib/state/knowledge-types.ts';
  import { problemLine } from '$lib/state/problem-line.ts';
  import { largeSaveRefused } from '$lib/state/refusal-lines.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Badge } from '$lib/ui/badge/index.js';
  import { Button } from '$lib/ui/button/index.js';

  import { frontMatterRefusal } from './front-matter-refusal.ts';

  interface Props {
    workspace: Workspace;
    wikiId: string;
    pageId: string;
    /** Whether the reader may write the page. */
    canEdit: boolean;
    /** Joins an open wiki on first write before sending the mutation. */
    container?: { writeJoined: <T>(write: () => Promise<T>) => Promise<T> };
  }

  let { workspace, wikiId, pageId, canEdit, container }: Props = $props();

  const uid = $props.id();
  const knowledge = $derived(workspace.backend.knowledge);

  /** A property as it is being written: its value as the field holds it. */
  interface DraftProperty {
    /** Tells the row apart while it is written. */
    id: number;
    key: string;
    type: PropertyKind;
    value: string;
    checked: boolean;
  }

  let kept = $state.raw<PageFrontmatter>();
  let editing = $state(false);
  let saving = $state(false);
  let problem = $state('');
  let aliases = $state('');
  let tags = $state('');
  let rows = $state<DraftProperty[]>([]);
  let made = 0;
  let here = true;

  onMount(() => {
    void knowledge
      ?.properties(wikiId, pageId)
      .then((read) => {
        if (here) kept = read;
      })
      .catch((error: unknown) => {
        // Said, not shown empty: an empty bar saved would write the page's front matter away.
        if (here) problem = problemLine(error, m.knowledge_not_read);
      });
    return () => {
      here = false;
    };
  });

  const empty = $derived(
    !kept || (kept.aliases.length === 0 && kept.tags.length === 0 && kept.properties.length === 0),
  );

  const KIND_NAMES: Record<PropertyKind, () => string> = {
    text: m.knowledge_kind_text,
    number: m.knowledge_kind_number,
    date: m.knowledge_kind_date,
    checkbox: m.knowledge_kind_checkbox,
    select: m.knowledge_kind_select,
    url: m.knowledge_kind_url,
  };

  const fieldLook =
    'max-w-full min-w-0 rounded-lg border border-input-border bg-transparent px-1.5 text-base text-foreground outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 disabled:opacity-50 dark:bg-input/30 fine:md:text-sm';
  const fieldClass = `h-8 ${fieldLook}`;

  function shown(property: PageProperty): string {
    if (property.type === 'checkbox') {
      return property.value === true ? m.knowledge_yes() : m.knowledge_no();
    }
    return String(property.value);
  }

  function edit(): void {
    const now = kept ?? { aliases: [], tags: [], properties: [] };
    // One a line: a name may hold a comma ("Doe, Jane"), never a line break.
    aliases = now.aliases.join('\n');
    tags = now.tags.join(' ');
    rows = now.properties.map((property) => ({
      id: (made += 1),
      key: property.key,
      type: property.type,
      value: property.type === 'checkbox' ? '' : String(property.value),
      checked: property.value === true,
    }));
    if (rows.length === 0) addRow();
    problem = '';
    editing = true;
  }

  function addRow(): void {
    if (rows.length < PROPERTIES_MAX) {
      rows.push({ id: (made += 1), key: '', type: 'text', value: '', checked: false });
    }
  }

  /** The front matter the form says, or why it says none. */
  function written(): PageFrontmatter | string {
    const properties: PageProperty[] = [];
    for (const row of rows) {
      const key = row.key.trim();
      if (key === '') continue;
      if (row.type === 'checkbox') {
        properties.push({ key, type: row.type, value: row.checked });
      } else if (row.type === 'number') {
        const raw = row.value.trim();
        const value = Number(raw);
        if (raw === '' || !Number.isFinite(value)) {
          return m.knowledge_not_a_number({ key });
        }
        properties.push({ key, type: row.type, value });
      } else {
        const raw = row.value.trim();
        if (raw !== '') {
          properties.push({ key, type: row.type, value: raw });
        }
      }
    }
    return {
      aliases: aliases.split(/\r?\n/).map((name) => name.trim()),
      tags: tags.split(/[\s,]+/).map((tag) => tag.trim()),
      properties,
    };
  }

  async function save(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!knowledge || saving) return;
    const front = written();
    if (typeof front === 'string') {
      problem = front;
      return;
    }
    saving = true;
    problem = '';
    const sent: PageFrontmatter = {
      aliases: front.aliases.filter((name) => name !== ''),
      tags: front.tags.filter((tag) => tag !== ''),
      properties: front.properties,
    };
    try {
      const run = (): Promise<PageFrontmatter> => knowledge.putProperties(wikiId, pageId, sent);
      kept = await (container ? container.writeJoined(run) : run());
      editing = false;
    } catch (error) {
      // A large save the server did not read is told plainly; the form stays, as written.
      // A rule the reader broke is named, for them to put right; anything else is said plainly.
      problem =
        largeSaveRefused(error) ??
        frontMatterRefusal(error, sent) ??
        problemLine(error, m.knowledge_not_saved);
    } finally {
      saving = false;
    }
  }
</script>

{#if knowledge && kept && (!empty || canEdit)}
  <section
    aria-labelledby="{uid}-heading"
    class="flex flex-col gap-2 pb-2 text-sm"
    data-testid="page-properties"
  >
    <h2 id="{uid}-heading" class="sr-only">{m.knowledge_properties()}</h2>
    {#if !editing}
      {#if !empty}
        <dl class="flex flex-col gap-1">
          {#if kept.tags.length > 0}
            <div class="flex flex-wrap items-center gap-1">
              <dt class="sr-only">{m.knowledge_tags()}</dt>
              {#each kept.tags as tag (tag)}
                <dd><Badge variant="secondary" data-tag={tag}>#{tag}</Badge></dd>
              {/each}
            </div>
          {/if}
          {#if kept.aliases.length > 0}
            <div class="flex min-w-0 gap-2">
              <dt class="shrink-0 text-muted-foreground">{m.knowledge_aliases()}</dt>
              <dd class="min-w-0 truncate" data-testid="page-aliases">{kept.aliases.join(', ')}</dd>
            </div>
          {/if}
          {#each kept.properties as property (property.key)}
            <div class="flex min-w-0 gap-2" data-property={property.key}>
              <dt class="shrink-0 text-muted-foreground">{property.key}</dt>
              <dd class="min-w-0 truncate">
                {#if property.type === 'url'}
                  {@const url = String(property.value)}
                  {#if isAllowedHref(url)}
                    <a
                      href={url}
                      rel="noopener noreferrer"
                      target="_blank"
                      class="underline-offset-2 hover:underline"
                    >
                      {url}
                    </a>
                  {:else}
                    <span>{url}</span>
                  {/if}
                {:else}
                  {shown(property)}
                {/if}
              </dd>
            </div>
          {/each}
        </dl>
      {/if}
      {#if canEdit}
        <Button
          variant="ghost"
          size="sm"
          class="self-start roomy:min-h-touch"
          data-print-hide
          onclick={edit}
        >
          {empty ? m.knowledge_properties_add() : m.knowledge_properties_edit()}
        </Button>
      {/if}
    {:else}
      <form class="flex flex-col gap-2" data-print-hide onsubmit={(event) => void save(event)}>
        <label class="flex flex-col gap-1">
          <span class="text-muted-foreground">{m.knowledge_aliases()}</span>
          <textarea
            class="{fieldLook} py-1"
            rows="2"
            bind:value={aliases}
            placeholder={m.knowledge_aliases_hint()}
            data-testid="page-aliases-input"></textarea>
        </label>
        <label class="flex flex-col gap-1">
          <span class="text-muted-foreground">{m.knowledge_tags()}</span>
          <input
            class={fieldClass}
            bind:value={tags}
            placeholder={m.knowledge_tags_hint()}
            data-testid="page-tags-input"
          />
        </label>
        <ul class="flex flex-col gap-1" aria-label={m.knowledge_properties()}>
          {#each rows as row, index (row.id)}
            <li class="flex flex-wrap items-center gap-1" data-testid="page-property-row">
              <input
                class={fieldClass}
                aria-label={m.knowledge_property_name()}
                placeholder={m.knowledge_property_name()}
                bind:value={row.key}
              />
              <select
                class="{fieldClass} pr-8"
                aria-label={m.knowledge_property_kind()}
                bind:value={row.type}
              >
                {#each PROPERTY_KINDS as kind (kind)}
                  <option value={kind}>{KIND_NAMES[kind]()}</option>
                {/each}
              </select>
              {#if row.type === 'checkbox'}
                <input
                  type="checkbox"
                  class="size-4"
                  aria-label={m.knowledge_property_value()}
                  bind:checked={row.checked}
                />
              {:else}
                <input
                  class="{fieldClass} min-w-0 flex-1"
                  aria-label={m.knowledge_property_value()}
                  placeholder={m.knowledge_property_value()}
                  type={row.type === 'number'
                    ? 'number'
                    : row.type === 'date'
                      ? 'date'
                      : row.type === 'url'
                        ? 'url'
                        : 'text'}
                  step={row.type === 'number' ? 'any' : undefined}
                  value={row.value}
                  oninput={(event) => {
                    row.value = event.currentTarget.value;
                  }}
                />
              {/if}
              <Button
                variant="ghost"
                size="sm"
                aria-label={m.knowledge_property_remove({ key: row.key || String(index + 1) })}
                onclick={() => rows.splice(index, 1)}
              >
                ×
              </Button>
            </li>
          {/each}
        </ul>
        <div class="flex flex-wrap items-center gap-2">
          {#if rows.length < PROPERTIES_MAX}
            <Button variant="ghost" size="sm" onclick={addRow}>{m.knowledge_property_add()}</Button>
          {/if}
          <Button type="submit" size="sm" aria-disabled={saving}>{m.knowledge_save()}</Button>
          <Button variant="ghost" size="sm" onclick={() => (editing = false)}>
            {m.knowledge_cancel()}
          </Button>
        </div>
        {#if problem}
          <p role="alert" class="text-destructive">{problem}</p>
        {/if}
      </form>
    {/if}
  </section>
{:else if knowledge && !kept && problem}
  <p role="alert" class="pb-2 text-sm text-destructive">{problem}</p>
{/if}
