<!--
  An intake form as whoever holds its address will see it, over what its editor holds and
  nobody saved yet. It is filled in as the form itself is, its questions coming and going
  with the answers, and sends nothing: its button shows the thanks.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { PropertyTemplate } from '$lib/logic/wire.ts';
  import type { BoardFormSettings } from '$lib/state/board-form-types.ts';

  import { formShown } from './form-settings.ts';
  import IntakeForm from './IntakeForm.svelte';

  interface Props {
    settings: BoardFormSettings;
    properties: readonly PropertyTemplate[];
  }

  let { settings, properties }: Props = $props();

  const form = $derived(formShown(settings, properties));
</script>

<!-- What scrolls here is this, and not the page (IntakeForm.svelte). -->
<div
  class="grid min-h-0 flex-1 content-start gap-5 overflow-y-auto bg-background px-4 py-4"
  style="scroll-padding-block-start: 4rem"
  data-testid="form-preview"
>
  <p class="rounded-lg border p-3 text-sm text-muted-foreground">{m.intake_preview_note()}</p>
  <header class="grid gap-2">
    <h3 class="text-xl font-semibold break-words">{form.title || m.boardform_untitled()}</h3>
    {#if form.description}
      <p class="text-base break-words whitespace-pre-line text-muted-foreground">
        {form.description}
      </p>
    {/if}
  </header>
  <IntakeForm {form} send={() => Promise.resolve({ thankYouMessage: form.thankYouMessage })} />
</div>
