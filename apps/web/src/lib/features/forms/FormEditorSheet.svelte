<!--
  Making or changing an intake form of a board, in a sheet over the share
  dialog: its title and description, the words of its title question, button
  and thanks, its questions (`FormQuestionsEditor`), what every card gets
  unasked and what is drawn for it (`FormCardValuesEditor`), and the consent
  it asks for. Nothing is sent until "Save"; what the server refuses is said
  above the buttons and the sheet stays open. The sheet is the whole width of
  a phone, and scrolls inside while its title and buttons stay.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import SubmitButton from '$lib/components/submit-button/SubmitButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import type { Container } from '$lib/logic/wire.ts';
  import type { BoardForm, BoardFormSettings } from '$lib/state/board-form-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import * as Sheet from '$lib/ui/sheet/index.js';
  import { Switch } from '$lib/ui/switch/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  import FormCardValuesEditor from './FormCardValuesEditor.svelte';
  import { formProblem } from './form-problems.ts';
  import FormQuestionsEditor from './FormQuestionsEditor.svelte';

  interface Props {
    open: boolean;
    board: Container;
    /** The form changed; none for a new one. */
    form: BoardForm | undefined;
    /** Sends the settings; the sheet closes once they are taken. */
    onSave: (settings: BoardFormSettings) => Promise<void>;
  }

  let { open = $bindable(), board, form, onSave }: Props = $props();
  const uid = $props.id();

  function settingsOf(of: BoardForm | undefined): BoardFormSettings {
    return {
      title: of?.title ?? '',
      description: of?.description ?? '',
      enabled: of?.enabled ?? true,
      submitLabel: of?.submitLabel ?? '',
      thankYouMessage: of?.thankYouMessage ?? '',
      titleFieldLabel: of?.titleFieldLabel ?? '',
      fields: of?.fields.map((field) => ({ ...field })) ?? [],
      defaultProperties: { ...of?.defaultProperties },
      consentRequired: of?.consentRequired ?? false,
      consentText: of?.consentText ?? '',
      randomAssignment: of?.randomAssignment
        ? { ...of.randomAssignment, optionIds: [...of.randomAssignment.optionIds] }
        : undefined,
    };
  }

  // The sheet is made anew for each form it opens on: what it was given is where it starts.
  let draft = $state(untrack(() => settingsOf(form)));
  /** What the form sets unasked or draws, which no question may ask for. */
  const reserved = $derived(
    new Set([
      ...Object.keys(draft.defaultProperties),
      ...(draft.randomAssignment ? [draft.randomAssignment.propertyId] : []),
    ]),
  );
  let saving = $state(false);
  let failure = $state('');

  closeOnBack(
    () => open,
    () => {
      open = false;
    },
  );

  async function save(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (saving || draft.title.trim() === '') return;
    saving = true;
    failure = '';
    try {
      await onSave({ ...$state.snapshot(draft), title: draft.title.trim() });
      open = false;
    } catch (error) {
      failure = formProblem(error);
    } finally {
      saving = false;
    }
  }
</script>

<Sheet.Root bind:open>
  <Sheet.Content
    side="right"
    class="w-full gap-0 p-0 data-[side=right]:w-full data-[side=right]:sm:max-w-lg"
    data-testid="form-editor"
  >
    <Sheet.Header class="border-b px-4 py-3">
      <Sheet.Title class="pr-10 text-base font-semibold">
        {form ? m.boardform_editor_edit() : m.boardform_editor_new()}
      </Sheet.Title>
    </Sheet.Header>
    <form id={`${uid}-form`} class="flex min-h-0 flex-1 flex-col" onsubmit={save}>
      <div class="grid min-h-0 flex-1 content-start gap-5 overflow-y-auto px-4 py-4">
        <label class="grid gap-1 text-sm">
          {m.boardform_form_title()}
          <Input
            class="roomy:min-h-touch"
            bind:value={draft.title}
            required
            maxlength={200}
            data-testid="form-editor-title"
          />
        </label>
        <label class="grid gap-1 text-sm">
          {m.boardform_form_description()}
          <Textarea bind:value={draft.description} maxlength={4000} class="min-h-16" />
        </label>
        <label class="grid gap-1 text-sm">
          {m.boardform_title_label()}
          <Input
            class="roomy:min-h-touch"
            bind:value={draft.titleFieldLabel}
            placeholder={m.intake_title_default()}
            maxlength={200}
          />
        </label>

        <FormQuestionsEditor
          bind:fields={draft.fields}
          properties={board.cardProperties}
          {reserved}
        />

        <FormCardValuesEditor
          bind:defaults={draft.defaultProperties}
          bind:assignment={draft.randomAssignment}
          properties={board.cardProperties}
          asked={new Set(draft.fields.map((field) => field.propertyId))}
        />

        <section class="grid gap-2">
          <label class="flex min-h-touch items-center justify-between gap-3 text-sm font-semibold">
            {m.boardform_consent()}
            <Switch bind:checked={draft.consentRequired} data-testid="form-editor-consent" />
          </label>
          {#if draft.consentRequired}
            <label class="grid gap-1 text-sm">
              {m.boardform_consent_text()}
              <Textarea
                bind:value={draft.consentText}
                maxlength={4000}
                placeholder={m.intake_consent_default()}
                class="min-h-16"
                data-testid="form-editor-consent-text"
              />
            </label>
          {/if}
        </section>

        <label class="grid gap-1 text-sm">
          {m.boardform_submit_label()}
          <Input
            class="roomy:min-h-touch"
            bind:value={draft.submitLabel}
            placeholder={m.intake_submit()}
            maxlength={200}
          />
        </label>
        <label class="grid gap-1 text-sm">
          {m.boardform_thanks()}
          <Textarea
            bind:value={draft.thankYouMessage}
            maxlength={4000}
            placeholder={m.intake_thanks()}
            class="min-h-16"
          />
        </label>
      </div>
      <div class="grid gap-2 border-t px-4 py-3">
        <p class="text-sm text-destructive empty:hidden" role="alert">{failure}</p>
        <div class="flex justify-end gap-2">
          <Button variant="outline" class="roomy:min-h-touch" onclick={() => (open = false)}>
            {m.boardform_cancel()}
          </Button>
          <SubmitButton
            working={saving}
            disabled={draft.title.trim() === ''}
            testId="form-editor-save"
          >
            {m.boardform_save()}
          </SubmitButton>
        </div>
      </div>
    </form>
  </Sheet.Content>
</Sheet.Root>
