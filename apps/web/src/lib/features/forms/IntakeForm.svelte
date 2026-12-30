<!--
  An intake form, filled in and sent: the card's title, the questions shown by
  the answers so far (a question that waits for an earlier answer appears and
  goes as that answer changes; what it held is kept, not sent while it is
  hidden, and what was said wrong of it goes with it), a note, and consent where the form asks for it. What is missing is
  said under each question before anything is sent; what the server refuses is
  said there too. An answer refused under a question not shown here, as one
  the form no longer asks, or as a choice its question no longer offers
  (`unknown_option`), means that the form changed since it was read: that is
  said, and the form is read again once (`onChanged`); a choice no longer
  offered is dropped, every other answer stays, and the questions shown whose
  choices went are named. A form whose consent text changed since it was read
  (`consent_changed`: the consent sent was to other words, or to none) is read
  again too, with every answer kept and consent unchecked, saying that the
  text changed, and the questions whose choices went named as above. Consent
  is to the words shown when the box was checked, sent as their digest: any
  reading of the form that shows other words unchecks it, one that shows the
  same words keeps it, and the box takes no check while the form is read
  again. Once sent, the form says its thanks and offers to send another.

  Over the questions is how many of the answers needed are given. Where the form
  has an address (`token`), what is typed is kept for the tab until it is sent
  (intake-draft.ts): a page loaded again has it back, says so, and offers to
  clear it.
-->
<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';

  import { FORMS } from '$lib/api/contract-bounds.ts';
  import SubmitButton from '$lib/components/submit-button/SubmitButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    keptAnswers,
    pointerMember,
    shownFields,
    submittedValues,
    type Answer,
  } from '$lib/logic/intake-form.ts';
  import type { FormSubmission, PublicForm } from '$lib/state/board-form-types.ts';
  import { isBackendError } from '$lib/state/backend.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  import { forgetDraft, forgetSent, keepDraft, readDraft } from './intake-draft.ts';
  import { CONSENT_POINTER, intakeProgress, pointerOf, TITLE_POINTER } from './intake-progress.ts';
  import IntakeField from './IntakeField.svelte';
  import IntakeProgressBar from './IntakeProgressBar.svelte';

  interface Props {
    form: PublicForm;
    /** The form's address, whose draft is kept; without one nothing is. */
    token?: string;
    /** Sends the answers; the answer is the thanks to show. */
    send: (submission: FormSubmission) => Promise<{ thankYouMessage: string }>;
    /**
     * Reads the form again: it asks otherwise than it did when it was read.
     * The form read, once it is the one shown; nothing if it was not read.
     */
    onChanged?: () => Promise<PublicForm | undefined>;
  }

  /** What reading the form again changed of what was filled in. */
  interface Reread {
    /** The questions whose chosen options went. */
    dropped: string[];
    /** Whether the consent given went, as the form shows other words. */
    consentWent: boolean;
  }

  /** What was agreed to: the words' digest, where the form told one. */
  interface Agreement {
    digest: string | undefined;
  }

  /**
   * No agreement to `_words`, the words the form shows: what consent starts
   * at, and goes back to whenever the words change.
   */
  const noAgreementTo = (_words: string): Agreement | undefined => undefined;

  let { form, token, send, onChanged }: Props = $props();
  const uid = $props.id();

  /** What was typed here before the page was loaded again. */
  const draft = untrack(() => (token === undefined ? undefined : readDraft(token, form.fields)));
  /**
   * Whether to say that the draft is back, which waits for the region it is said in: one
   * that comes into the page with its words is often not read out.
   */
  let restored = $state(false);
  onMount(() => {
    const frame = requestAnimationFrame(() => {
      restored = draft !== undefined;
    });
    return () => {
      cancelAnimationFrame(frame);
    };
  });
  let title = $state(draft?.title ?? '');
  let note = $state(draft?.note ?? '');
  /** The consent words the form shows: their digest, where it tells one, and their text. */
  const shownWords = $derived(`${form.consentDigest ?? ''}\n${form.consentText}`);
  /**
   * The words agreed to, as the form showed them when the box was checked:
   * their digest, where it told one. Unchecking takes it back, and so does a
   * form that shows other words, however it was read; one that shows the same
   * words keeps it.
   */
  let agreedTo = $derived(noAgreementTo(shownWords));
  const consent = $derived(agreedTo !== undefined);
  /** The reading of the form under way, once it changed; a later one replaces it. */
  let rereading = $state.raw<object>();
  let answers = $state<Record<string, Answer>>({ ...draft?.answers });
  /** What is wrong, by the JSON Pointer of the member of the submission. */
  let errors = $state.raw<Record<string, string>>({});
  /** What went wrong with the sending as a whole. */
  let failure = $state('');
  let sending = $state(false);
  /** The thanks, once the form was sent. */
  let thanks = $state<string>();

  const shown = $derived(shownFields(form.fields, answers));
  const progress = $derived(intakeProgress(form, { title, answers, consented: consent }));

  $effect(() => {
    // Once sent it is no draft: the values are still here, for the thanks to stand over.
    if (token === undefined || thanks !== undefined) return;
    keepDraft(token, form.fields, { title, note, answers: $state.snapshot(answers) });
  });

  /** What is said of an answer that is missing. */
  const missingText = (pointer: string): string =>
    pointer === CONSENT_POINTER ? m.intake_error_consent() : m.intake_error_required();

  /** Whether two answers are the same choice, text or choices. */
  const sameAnswer = (one: Answer | undefined, other: Answer | undefined): boolean =>
    typeof one === 'string' || typeof other === 'string' || !one || !other
      ? one === other
      : one.length === other.length && one.every((value, at) => value === other[at]);

  /**
   * The server's refusals, by pointer; what names no member is the failure of the
   * whole. `sent` is what each question held when the refused answers were sent.
   */
  async function refused(error: unknown, sent: Record<string, Answer>): Promise<void> {
    if (!isBackendError(error)) {
      failure = m.intake_send_failed();
      return;
    }
    if (error.status === 429 && error.reason === 'form_quota') {
      failure = m.intake_form_full();
      return;
    }
    if (error.status === 429) {
      const minutes = Math.max(1, Math.ceil((error.retryAfter ?? 60) / 60));
      failure = m.intake_rate_limited({ minutes: String(minutes) });
      return;
    }
    if (error.status === 404) {
      failure = m.intake_gone();
      return;
    }
    if (error.status === 409 && error.reason === 'consent_changed') {
      agreedTo = undefined;
      errors = {};
      failure = m.intake_consent_changed();
      const read = await readAgain();
      if (read === undefined) return;
      // Said as missing once the form read again is the one shown, if it asks for consent.
      if (form.consentRequired) errors = { [CONSENT_POINTER]: m.intake_error_consent() };
      if (read.dropped.length > 0) choicesWent(read.dropped, failure);
      return;
    }
    const found: Record<string, string> = {};
    for (const entry of error.errors) {
      if (!entry.pointer) continue;
      const required = entry.reason === 'required';
      found[entry.pointer] =
        required || entry.pointer === CONSENT_POINTER
          ? missingText(entry.pointer)
          : m.intake_error_invalid();
    }
    errors = found;
    const stale: string[] = [];
    const changed = error.errors.some((entry) => {
      const asked = entry.pointer ? pointerMember(entry.pointer, 'values') : undefined;
      if (asked !== undefined && entry.reason === 'unknown_option') stale.push(asked);
      return asked !== undefined && (!shown.has(asked) || entry.reason === 'unknown');
    });
    if (!changed && stale.length === 0) {
      failure = Object.keys(found).length > 0 ? m.intake_errors_summary() : m.intake_send_failed();
      return;
    }
    failure = m.intake_form_changed();
    const read = await readAgain();
    // A consent the form read again took back, as it shows other words, is said first.
    const consentWent = read?.consentWent === true ? m.intake_consent_changed() : undefined;
    if (consentWent !== undefined) failure = `${consentWent} ${failure}`;
    // The choices that went are the answers the form read again dropped. Unread, they
    // are those the server named that still hold what was sent: one changed since is
    // clear, whatever was said meanwhile (a sending again replaces what is said wrong).
    const went = read ? read.dropped : stale.filter((id) => sameAnswer(answers[id], sent[id]));
    if (went.length > 0) choicesWent(went, consentWent);
  }

  /**
   * Reads the form again, once, and keeps what still applies of the answers
   * (`keptAnswers`): what the reading changed of what was filled in, or nothing
   * if the form was not read, or a later reading is the one shown. A consent
   * the form read again took back, as it shows other words, is said as missing.
   */
  async function readAgain(): Promise<Reread | undefined> {
    const mine = {};
    rereading = mine;
    const agreed = agreedTo !== undefined;
    try {
      const fresh = await onChanged?.();
      if (!fresh) return undefined;
      const kept = keptAnswers(fresh.fields, answers);
      answers = kept.answers;
      const consentWent = agreed && agreedTo === undefined && form.consentRequired;
      if (consentWent) errors = { ...errors, [CONSENT_POINTER]: m.intake_error_consent() };
      return { dropped: kept.dropped, consentWent };
    } finally {
      if (rereading === mine) rereading = undefined;
    }
  }

  /**
   * Says which questions' choices went since the form was read, each under
   * itself too, after `notice` where there is one. A question the answers left
   * hide, which cannot be answered again, is not named.
   */
  function choicesWent(stale: readonly string[], notice?: string): void {
    const again = form.fields.filter(
      ({ propertyId }) => stale.includes(propertyId) && shown.has(propertyId),
    );
    const labels = again.map((field) => field.label);
    const said = { ...errors };
    for (const { propertyId } of again) said[pointerOf(propertyId)] = m.intake_choice_gone();
    errors = said;
    if (labels.length === 0) return;
    const changed = m.intake_choices_changed({ questions: labels.join(', ') });
    failure = notice === undefined ? changed : `${notice} ${changed}`;
  }

  /**
   * Moves to the first answer said wrong, once it is drawn as such; where none is, back to
   * `held`, which lost the focus while the form was locked, unless it went on elsewhere.
   */
  async function focusFirstError(root: HTMLFormElement, held?: Element | null): Promise<void> {
    await tick();
    const wrong = root.querySelector<HTMLElement>('[aria-invalid="true"]');
    if (wrong) wrong.focus();
    else if (held instanceof HTMLElement && document.activeElement === document.body) held.focus();
  }

  async function submit(event: SubmitEvent & { currentTarget: HTMLFormElement }): Promise<void> {
    event.preventDefault();
    const root = event.currentTarget;
    if (sending) return;
    failure = '';
    errors = Object.fromEntries(progress.missing.map((id) => [id, missingText(id)]));
    if (progress.firstMissingId !== undefined) {
      failure = m.intake_errors_summary();
      await focusFirstError(root);
      return;
    }
    const held = document.activeElement;
    sending = true;
    const sent = { title, note, answers: $state.snapshot(answers) };
    const { fields } = form;
    let refusal: { error: unknown } | undefined;
    try {
      const received = await send({
        title: title.trim(),
        note,
        values: submittedValues(form.fields, answers),
        consentAccepted: consent,
        // The words agreed to, as they were when the box was checked: the server
        // takes the consent only to the words it has.
        ...(form.consentRequired && agreedTo?.digest !== undefined
          ? { consentDigest: agreedTo.digest }
          : {}),
      });
      thanks = received.thankYouMessage.trim() || m.intake_thanks();
      if (token !== undefined) forgetSent(token, fields, sent);
    } catch (error) {
      refusal = { error };
    } finally {
      // The button takes a press again by the time what is wrong is shown, while
      // a form that changed is read again.
      sending = false;
    }
    if (refusal === undefined) return;
    await refused(refusal.error, sent.answers);
    await focusFirstError(root, held);
  }

  /** Takes away everything filled in, and the draft kept of it with it. */
  function startAnew(): void {
    if (token !== undefined) forgetDraft(token);
    restored = false;
    title = '';
    note = '';
    agreedTo = undefined;
    answers = {};
    errors = {};
    failure = '';
    thanks = undefined;
  }

  /** Clears the draft given back; its button goes with it, and the first question has the focus. */
  async function clearDraft(): Promise<void> {
    startAnew();
    await tick();
    document.getElementById(`${uid}-title`)?.focus();
  }

  /** Takes away what was said wrong of the member at `pointer`, once it is changed. */
  function clear(pointer: string): void {
    if (!(pointer in errors)) return;
    errors = Object.fromEntries(Object.entries(errors).filter(([key]) => key !== pointer));
  }

  /** Takes an answer, and takes away what was said wrong of it and of each question it hides. */
  function answer(propertyId: string, value: Answer): void {
    answers[propertyId] = value;
    clear(pointerOf(propertyId));
    for (const { propertyId: id } of form.fields) if (!shown.has(id)) clear(pointerOf(id));
  }
</script>

{#if thanks !== undefined}
  <div class="grid gap-4" role="status" data-testid="intake-thanks">
    <p class="text-base whitespace-pre-line">{thanks}</p>
    <Button
      variant="outline"
      class="min-h-touch justify-self-start"
      data-testid="intake-another"
      onclick={startAnew}
    >
      {m.intake_another()}
    </Button>
  </div>
{:else}
  <form class="intake" novalidate onsubmit={submit} data-testid="intake-form">
    <!-- Nothing changes under the answers being sent: what was changed would not be in them. -->
    <fieldset class="grid min-w-0 gap-5" disabled={sending}>
      <div
        class={restored
          ? 'flex flex-wrap items-center gap-2 text-sm text-muted-foreground'
          : 'sr-only'}
      >
        <p role="status" data-testid="intake-draft">{restored ? m.intake_draft_restored() : ''}</p>
        {#if restored}
          <Button
            variant="ghost"
            size="sm"
            class="roomy:min-h-touch"
            data-testid="intake-draft-clear"
            onclick={() => void clearDraft()}
          >
            {m.intake_draft_clear()}
          </Button>
        {/if}
      </div>
      <IntakeProgressBar {progress} />
      <div class="grid gap-1.5">
        <label for={`${uid}-title`} class="text-sm font-medium">
          {form.titleFieldLabel || m.intake_title_default()}
          <span class="font-normal text-muted-foreground">· {m.intake_required()}</span>
        </label>
        <Input
          id={`${uid}-title`}
          class="h-auto min-h-touch text-base"
          bind:value={title}
          oninput={() => {
            clear(TITLE_POINTER);
          }}
          maxlength={FORMS.submissionTitleMaxChars}
          required
          aria-invalid={errors[TITLE_POINTER] ? 'true' : undefined}
          aria-describedby={errors[TITLE_POINTER] ? `${uid}-title-error` : undefined}
          data-testid="intake-title"
        />
        {#if errors[TITLE_POINTER]}
          <p id={`${uid}-title-error`} class="text-sm text-destructive">{errors[TITLE_POINTER]}</p>
        {/if}
      </div>

      {#each form.fields as field, index (field.propertyId)}
        {#if shown.has(field.propertyId)}
          <IntakeField
            {field}
            id={`${uid}-f${index}`}
            value={answers[field.propertyId]}
            error={errors[pointerOf(field.propertyId)]}
            onChange={(value: Answer) => {
              answer(field.propertyId, value);
            }}
          />
        {/if}
      {/each}

      <div class="grid gap-1.5">
        <label for={`${uid}-note`} class="text-sm font-medium">{m.intake_note_label()}</label>
        <Textarea
          id={`${uid}-note`}
          class="min-h-24 text-base"
          bind:value={note}
          oninput={() => {
            clear('/note');
          }}
          maxlength={FORMS.submissionNoteMaxChars}
          aria-invalid={errors['/note'] ? 'true' : undefined}
          aria-describedby={errors['/note'] ? `${uid}-note-error` : undefined}
          data-testid="intake-note"
        />
        {#if errors['/note']}
          <p id={`${uid}-note-error`} class="text-sm text-destructive">{errors['/note']}</p>
        {/if}
      </div>

      {#if form.consentRequired}
        <div class="grid gap-1.5">
          <label class="flex min-h-touch items-center gap-3 text-base">
            <input
              type="checkbox"
              class="size-5 shrink-0 accent-primary"
              bind:checked={
                () => consent,
                (checked) => {
                  agreedTo = checked ? { digest: form.consentDigest } : undefined;
                }
              }
              disabled={rereading !== undefined}
              required
              aria-invalid={errors[CONSENT_POINTER] ? 'true' : undefined}
              aria-describedby={errors[CONSENT_POINTER] ? `${uid}-consent-error` : undefined}
              onchange={() => {
                clear(CONSENT_POINTER);
              }}
              data-testid="intake-consent"
            />
            <span class="min-w-0 break-words whitespace-pre-line">
              {form.consentText || m.intake_consent_default()}
            </span>
          </label>
          {#if errors[CONSENT_POINTER]}
            <p id={`${uid}-consent-error`} class="text-sm text-destructive">
              {errors[CONSENT_POINTER]}
            </p>
          {/if}
        </div>
      {/if}

      <p class="text-sm text-destructive empty:hidden" role="alert" data-testid="intake-failure">
        {failure}
      </p>
      <SubmitButton working={sending} class="min-h-touch w-full sm:w-auto" testId="intake-submit">
        {form.submitLabel || m.intake_submit()}
      </SubmitButton>
    </fieldset>
  </form>
{/if}

<style>
  /*
   * What the focus goes to stays clear of the progress, and what is wrong has its label in
   * sight. On what scrolls and not on the fields: Safari shows the caret of a field gone to
   * by keys, and passes over the margin of the field.
   */
  :global(:root:has(form.intake)) {
    scroll-padding-block-start: 4rem;
  }
  form :global([aria-invalid='true']) {
    scroll-margin-block: 3rem 7rem;
  }
</style>
