<!--
  The studio's citation tab: references read from a `.bib` or `.ris` file or
  pasted entries, the style (APA 7th or KCI), the references chosen for a
  citation, which goes into the body at the caret, and the reference list
  of everything loaded, which goes in as paragraphs under a heading.
-->
<script lang="ts">
  import type { Editor } from '@tiptap/core';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  import { bibliography, inlineCitation, segmentsMarkdown, yearLabels } from './cite/format.ts';
  import { fullName } from './cite/reference.ts';
  import { canWrite, insertMarkdown, insertText } from './insert.ts';
  import type { StudioState } from './studio.svelte.ts';

  interface Props {
    studio: StudioState;
    editor: Editor | undefined;
    onSaid: (text: string) => void;
  }

  let { studio, editor, onSaid }: Props = $props();

  const uid = $props.id();
  let pasted = $state('');
  const field =
    'h-9 w-full rounded-md border border-input-border bg-background px-3 text-base text-foreground outline-none focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 fine:md:text-sm roomy:min-h-touch';

  const labels = $derived(yearLabels(studio.references));
  const citation = $derived(inlineCitation(studio.chosenReferences, studio.style, labels));
  const list = $derived(bibliography(studio.references, studio.style));

  async function chooseFile(event: Event & { currentTarget: HTMLInputElement }): Promise<void> {
    const input = event.currentTarget;
    for (const file of input.files ?? []) studio.loadReferences(await file.text());
    input.value = '';
  }

  function insertList(): void {
    const markdown = [`## ${m.academic_cite_heading()}`, ...list.map(segmentsMarkdown)].join(
      '\n\n',
    );
    onSaid(insertMarkdown(editor, markdown) ? m.academic_inserted() : m.academic_not_inserted());
  }
</script>

<div class="grid min-w-0 gap-4">
  <div class="grid gap-1.5">
    <Label for="{uid}-file">{m.academic_cite_file()}</Label>
    <Input
      id="{uid}-file"
      type="file"
      multiple
      accept=".bib,.ris,.txt"
      class="roomy:min-h-touch"
      data-testid="academic-cite-file"
      onchange={(event: Event & { currentTarget: HTMLInputElement }) => void chooseFile(event)}
    />
  </div>
  <div class="grid gap-1.5">
    <Label for="{uid}-paste">{m.academic_cite_paste()}</Label>
    <Textarea
      id="{uid}-paste"
      bind:value={pasted}
      rows={4}
      class="max-h-40 font-mono"
      placeholder={m.academic_cite_paste_placeholder()}
      data-testid="academic-cite-paste"
    />
    <Button
      variant="secondary"
      class="justify-self-start roomy:min-h-touch"
      disabled={pasted.trim() === ''}
      onclick={() => {
        if (studio.loadReferences(pasted) > 0) pasted = '';
      }}
    >
      {m.academic_cite_load()}
    </Button>
  </div>
  {#if studio.citeProblem}
    <p role="alert" class="text-sm text-destructive">{m.academic_cite_none()}</p>
  {/if}

  {#if studio.references.length === 0}
    <p class="text-sm text-muted-foreground">{m.academic_cite_empty()}</p>
  {:else}
    <div class="grid gap-1.5 sm:max-w-sm">
      <Label for="{uid}-style">{m.academic_cite_style()}</Label>
      <select
        id="{uid}-style"
        class={field}
        bind:value={studio.style}
        data-testid="academic-cite-style"
      >
        <option value="apa">{m.academic_style_apa()}</option>
        <option value="kci">{m.academic_style_kci()}</option>
      </select>
    </div>
    <fieldset class="grid min-w-0 gap-1" data-testid="academic-references">
      <legend class="mb-1 text-sm font-medium">
        {m.academic_cite_choose({ count: studio.references.length })}
      </legend>
      {#each studio.references as reference (reference.key)}
        <label class="flex min-w-0 items-start gap-2 text-sm roomy:min-h-touch">
          <input
            type="checkbox"
            class="mt-0.5 size-4 shrink-0 accent-primary"
            checked={studio.chosen.includes(reference.key)}
            onchange={(event: Event & { currentTarget: HTMLInputElement }) => {
              studio.toggleReference(reference.key, event.currentTarget.checked);
            }}
          />
          <span class="min-w-0 break-words">
            {reference.authors.map(fullName).join(', ') || reference.title}
            ({labels.get(reference.key) || reference.year}) — {reference.title}
          </span>
        </label>
      {/each}
    </fieldset>
    <div class="grid gap-1.5">
      <p class="text-sm font-medium">{m.academic_cite_inline()}</p>
      <p
        class="min-h-6 rounded-md bg-muted px-2 py-1 text-sm break-words"
        data-testid="academic-citation"
      >
        {citation}
      </p>
      <Button
        class="justify-self-start roomy:min-h-touch"
        disabled={citation === '' || !canWrite(editor)}
        onclick={() => {
          onSaid(insertText(editor, citation) ? m.academic_inserted() : m.academic_not_inserted());
        }}
      >
        {m.academic_cite_insert()}
      </Button>
    </div>
    <section class="grid min-w-0 gap-1.5" aria-label={m.academic_cite_list()}>
      <p class="text-sm font-medium">{m.academic_cite_list()}</p>
      <ol class="grid gap-1 text-sm break-words" data-testid="academic-bibliography">
        {#each list as entry, index (index)}
          <li class="hanging">
            {#each entry as segment, at (at)}{#if segment.italic}<em>
                  {segment.text}
                </em>{:else}{segment.text}{/if}{/each}
          </li>
        {/each}
      </ol>
      <Button
        variant="secondary"
        class="justify-self-start roomy:min-h-touch"
        disabled={!canWrite(editor)}
        onclick={insertList}
      >
        {m.academic_cite_insert_list()}
      </Button>
    </section>
  {/if}
</div>

<style>
  /* A reference list's hanging indent (scoped, so the boot stylesheet gains nothing). */
  .hanging {
    padding-inline-start: 1.5rem;
    text-indent: -1.5rem;
  }
</style>
