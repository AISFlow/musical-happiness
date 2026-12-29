<!--
  A button that offers the templates of an entry, each with the sections it has. What is
  picked is told once the dialog is gone, so that the focus can go to what was made of it.
-->
<script lang="ts">
  import LayoutTemplateIcon from '@lucide/svelte/icons/layout-template';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import {
    JOURNAL_TEMPLATES,
    sectionsOf,
    type JournalTemplate,
  } from '$lib/logic/journal-templates.ts';
  import * as Dialog from '$lib/ui/dialog/index.js';

  import { SECTION_NAMES, TEMPLATE_NAMES } from './journal-template-words.ts';

  interface Props {
    /** What picking one does: of the button, and the dialog's title. */
    label: string;
    hint: string;
    disabled?: boolean;
    variant?: 'ghost' | 'outline';
    onPick: (template: JournalTemplate) => void;
  }

  let { label, hint, disabled = false, variant = 'ghost', onPick }: Props = $props();

  let open = $state(false);
  let picked: JournalTemplate | undefined;
</script>

<IconButton
  {label}
  {variant}
  {disabled}
  aria-haspopup="dialog"
  data-testid="journal-template-open"
  onclick={() => {
    open = true;
  }}
>
  <LayoutTemplateIcon class="size-4" aria-hidden="true" />
</IconButton>

<Dialog.Root bind:open>
  <Dialog.Content
    data-testid="journal-template-dialog"
    onCloseAutoFocus={(event: Event) => {
      const template = picked;
      picked = undefined;
      if (!template) return;
      event.preventDefault();
      onPick(template);
    }}
  >
    <Dialog.Header>
      <Dialog.Title>{label}</Dialog.Title>
      <Dialog.Description>{hint}</Dialog.Description>
    </Dialog.Header>
    <ul class="grid gap-2">
      {#each JOURNAL_TEMPLATES as template (template)}
        <li>
          <button
            type="button"
            data-testid="journal-template"
            data-template={template}
            class="grid w-full gap-1 rounded-md border px-3 py-2 text-left text-sm outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring roomy:min-h-touch"
            onclick={() => {
              picked = template;
              open = false;
            }}
          >
            <span class="font-medium">{TEMPLATE_NAMES[template]()}</span>
            <span class="text-xs text-muted-foreground">
              {sectionsOf(template)
                .map((section) => SECTION_NAMES[section]())
                .join(' · ')}
            </span>
          </button>
        </li>
      {/each}
    </ul>
  </Dialog.Content>
</Dialog.Root>
