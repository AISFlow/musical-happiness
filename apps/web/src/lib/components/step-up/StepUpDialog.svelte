<!--
  Asks the reader to show who they are again (`StepUpPrompt`): their password, or a
  passkey of this device, after which the session stands stepped up for 15 minutes.
  What the account has to show is read as the dialog opens (`ways`); a passkey is
  offered only where this browser uses them. Where a passkey alone will do and there
  is none to use, the dialog says so and offers nothing else.
-->
<script lang="ts">
  import { tick } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import { provideDialogFocus } from '$lib/layout/dialog-focus.svelte.ts';
  import { passkeysSupported } from '$lib/logic/webauthn.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  import type { StepUpPrompt } from './step-up-prompt.svelte.ts';

  interface Props {
    prompt: StepUpPrompt;
    /** What the account has to show: a password, a passkey. */
    ways: () => Promise<{ password: boolean; passkey: boolean }>;
    onPassword: (password: string) => Promise<void>;
    onPasskey: () => Promise<void>;
    /** What a refusal says. */
    describe: (error: unknown) => string;
  }

  let { prompt, ways, onPassword, onPasskey, describe }: Props = $props();

  const uid = $props.id();
  let content = $state<HTMLElement | null>(null);
  let field = $state<HTMLInputElement | null>(null);
  let password = $state('');
  let problem = $state('');
  let working = $state(false);
  let shown = $state.raw<{ password: boolean; passkey: boolean } | undefined>(undefined);
  let attemptTurn = 0;

  /** Reads what may be shown anew each time the prompt opens or changes policy. */
  $effect(() => {
    const open = prompt.open;
    const passkeyOnly = prompt.passkeyOnly;
    const turn = prompt.turn;
    const read = ways;
    attemptTurn += 1;
    working = false;
    problem = '';
    shown = undefined;
    if (!open) {
      password = '';
      return;
    }
    let active = true;
    void read().then(
      (has) => {
        if (!active || prompt.turn !== turn) return;
        shown = {
          password: has.password && !passkeyOnly,
          passkey: has.passkey && passkeysSupported(),
        };
      },
      () => {
        if (!active || prompt.turn !== turn) return;
        shown = { password: !passkeyOnly, passkey: passkeysSupported() };
      },
    );
    return () => {
      active = false;
      attemptTurn += 1;
    };
  });

  function close(): void {
    attemptTurn += 1;
    working = false;
    password = '';
    problem = '';
    prompt.closed();
  }

  closeOnBack(() => prompt.open, close);
  const dialogFocus = provideDialogFocus(() => prompt.open);
  $effect(() => {
    dialogFocus.bindSurface(content);
  });

  async function attempt(step: () => Promise<void>): Promise<void> {
    if (working || !prompt.open) return;
    const run = ++attemptTurn;
    const promptTurn = prompt.turn;
    working = true;
    problem = '';
    try {
      await step();
      if (run !== attemptTurn || prompt.turn !== promptTurn) return;
      password = '';
      prompt.stepped();
    } catch (error) {
      if (run !== attemptTurn || prompt.turn !== promptTurn) return;
      problem = describe(error);
      await tick();
      if (run !== attemptTurn || prompt.turn !== promptTurn) return;
      field?.focus();
    } finally {
      if (run === attemptTurn) working = false;
    }
  }
</script>

<Dialog.Root
  bind:open={
    () => prompt.open,
    (now: boolean) => {
      if (!now) close();
    }
  }
>
  <Dialog.Content
    bind:ref={content}
    data-testid="step-up-dialog"
    class="w-[min(26rem,calc(100%-2rem))] max-w-none sm:max-w-none"
    onCloseAutoFocus={(event: Event) => {
      dialogFocus.restore(event, content);
    }}
  >
    <Dialog.Header>
      <Dialog.Title id="{uid}-title">{m.step_up_title()}</Dialog.Title>
      <Dialog.Description>
        {prompt.passkeyOnly ? m.step_up_passkey_only() : m.step_up_description()}
      </Dialog.Description>
    </Dialog.Header>
    {#if shown}
      <div class="grid gap-3">
        {#if shown.passkey}
          <Button
            type="button"
            variant={shown.password ? 'outline' : 'default'}
            class="roomy:min-h-touch"
            disabled={working}
            onclick={() => void attempt(onPasskey)}
            data-testid="step-up-passkey"
          >
            {m.step_up_with_passkey()}
          </Button>
        {/if}
        {#if shown.password}
          <form
            class="grid gap-3"
            aria-labelledby="{uid}-title"
            onsubmit={(event: SubmitEvent) => {
              event.preventDefault();
              const entered = password;
              void attempt(() => onPassword(entered));
            }}
          >
            <div class="grid gap-1.5">
              <Label for="{uid}-password">{m.step_up_password()}</Label>
              <Input
                bind:ref={field}
                id="{uid}-password"
                type="password"
                bind:value={password}
                autocomplete="current-password"
                required
                aria-invalid={problem ? 'true' : undefined}
                aria-describedby="{uid}-problem"
                data-testid="step-up-password"
                class="roomy:h-touch roomy:text-base"
              />
            </div>
            <Button
              type="submit"
              class="roomy:min-h-touch"
              disabled={working}
              data-testid="step-up-submit"
            >
              {working ? m.step_up_working() : m.step_up_submit()}
            </Button>
          </form>
        {:else if !shown.passkey}
          <p class="text-sm text-muted-foreground" data-testid="step-up-none">
            {m.step_up_no_passkey()}
          </p>
        {/if}
        <p
          id="{uid}-problem"
          class="text-sm text-destructive empty:hidden"
          role="alert"
          data-testid="step-up-problem"
        >
          {problem}
        </p>
      </div>
    {/if}
  </Dialog.Content>
</Dialog.Root>
