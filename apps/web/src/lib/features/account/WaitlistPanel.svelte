<!--
  Lazily loaded waitlist capture panel shown on SignInPage only when the
  server's signup valve is set to `waitlist` or `edu_and_invite`.
-->
<script lang="ts">
  import { WAITLIST } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    isBackendError,
    type JoinWaitlistRequest,
    type SignupValve,
  } from '$lib/state/backend.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  interface Props {
    valve: SignupValve;
    onJoin: (request: JoinWaitlistRequest) => Promise<void>;
  }

  let { valve, onJoin }: Props = $props();

  const uid = $props.id();
  let open = $state(false);
  let email = $state('');
  let note = $state('');
  let acceptedPrivacy = $state(false);
  let working = $state(false);
  let done = $state(false);
  let problem = $state('');

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (working) return;
    working = true;
    problem = '';
    done = false;
    try {
      await onJoin({
        email: email.trim(),
        note: note.trim(),
        language: document.documentElement.lang || 'en',
        acceptedPrivacy,
      });
      email = '';
      note = '';
      acceptedPrivacy = false;
      done = true;
    } catch (error) {
      problem =
        isBackendError(error) && error.status === 429
          ? m.account_rate_limited()
          : m.waitlist_failed();
    } finally {
      working = false;
    }
  }
</script>

<section class="grid gap-3 rounded-md border p-3 text-sm" data-testid="waitlist-panel">
  <p class="text-muted-foreground">
    {valve === 'edu_and_invite' ? m.account_valve_edu_hint() : m.account_valve_waitlist_hint()}
  </p>

  {#if !open}
    <Button
      type="button"
      variant="outline"
      class="justify-self-start roomy:min-h-touch"
      data-testid="waitlist-open"
      onclick={() => {
        open = true;
      }}
    >
      {m.waitlist_title()}
    </Button>
  {:else}
    <form class="grid gap-3" onsubmit={(event) => void submit(event)} data-testid="waitlist-form">
      <div class="grid gap-1.5">
        <Label for="{uid}-email">{m.waitlist_email_label()}</Label>
        <Input
          id="{uid}-email"
          type="email"
          bind:value={email}
          autocomplete="email"
          required
          data-testid="waitlist-email"
          class="roomy:h-touch roomy:text-base"
        />
      </div>
      <div class="grid gap-1.5">
        <Label for="{uid}-note">{m.waitlist_note_label()}</Label>
        <Input
          id="{uid}-note"
          bind:value={note}
          maxlength={WAITLIST.noteMaxChars}
          data-testid="waitlist-note"
          class="roomy:h-touch roomy:text-base"
        />
      </div>
      <label class="flex items-start gap-2 text-xs text-muted-foreground">
        <input
          type="checkbox"
          bind:checked={acceptedPrivacy}
          required
          data-testid="waitlist-consent"
          class="mt-0.5"
        />
        <span>{m.waitlist_privacy_label()}</span>
      </label>

      {#if done}
        <p class="text-xs text-muted-foreground" role="status" data-testid="waitlist-done">
          {m.waitlist_done()}
        </p>
      {/if}
      {#if problem}
        <p class="text-xs text-destructive" role="alert" data-testid="waitlist-problem">
          {problem}
        </p>
      {/if}

      <div class="flex flex-wrap gap-2">
        <Button
          type="submit"
          size="sm"
          class="roomy:min-h-touch"
          disabled={working}
          data-testid="waitlist-submit"
        >
          {working ? m.account_working() : m.waitlist_submit()}
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          class="roomy:min-h-touch"
          onclick={() => {
            open = false;
          }}
        >
          {m.shared_cancel()}
        </Button>
      </div>
    </form>
  {/if}
</section>
