<!--
  The account's passkeys, in the security part of the account settings
  (`/?settings=security`): each with its name, when it was added and last used,
  renamed in place or removed after asking; and a new one made on this device
  through the browser's own prompt. Changing them asks the session to step up first
  (`StepUpDialog.svelte`). A browser that makes no passkeys is told so, and lists
  the account's all the same.
-->
<script lang="ts">
  import { NAMES } from '$lib/api/contract-bounds.ts';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import StepUpDialog from '$lib/components/step-up/StepUpDialog.svelte';
  import { StepUpPrompt } from '$lib/components/step-up/step-up-prompt.svelte.ts';
  import { passkeysSupported } from '$lib/logic/webauthn.ts';
  import type { Passkey, Security } from '$lib/state/security.ts';
  import { securityProblem, stepUpAsked } from '$lib/state/security-words.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  interface Props {
    /** The calls of the account's security (`Account.security`). */
    security: () => Promise<Security>;
    /** Does it; a session that is over is told, and passed on. */
    signedIn: <T>(doing: () => Promise<T>) => Promise<T>;
    /** Shows the account's password again (`Backend.confirmPassword`). */
    confirmPassword: (password: string) => Promise<void>;
    /** The part was asked for by name: it scrolls into view. */
    reveal?: boolean;
  }

  let { security, signedIn, confirmPassword, reveal = false }: Props = $props();

  const uid = $props.id();
  const supported = passkeysSupported();
  const prompt = new StepUpPrompt();
  const dates = $derived(new Intl.DateTimeFormat(getLocale(), { dateStyle: 'medium' }));

  let passkeys = $state<Passkey[] | undefined>(undefined);
  let unread = $state(false);
  let problem = $state('');
  let working = $state(false);
  let label = $state(m.passkeys_default_name());
  /** The passkey being renamed, and the name it is given. */
  let renaming = $state<{ id: string; label: string } | undefined>(undefined);
  let removing = $state<Passkey | undefined>(undefined);
  let asking = $state(false);
  let loadSeq = 0;
  let alive = true;

  async function load(): Promise<void> {
    const seq = ++loadSeq;
    unread = false;
    try {
      const loaded = await signedIn(async () => (await security()).passkeys());
      if (!alive || seq !== loadSeq) return;
      passkeys = loaded;
    } catch {
      if (!alive || seq !== loadSeq) return;
      unread = true;
    }
  }

  $effect(() => {
    alive = true;
    void load();
    return () => {
      alive = false;
      loadSeq += 1;
    };
  });

  function revealed(section: HTMLElement): void {
    if (reveal) section.scrollIntoView({ block: 'nearest' });
  }

  /** Does `change` once the session stepped up, says what refused it, and reads the list again. */
  async function changing(change: (calls: Security) => Promise<unknown>): Promise<boolean> {
    if (working) return false;
    working = true;
    problem = '';
    try {
      const calls = await security();
      await signedIn(() => prompt.retrying(() => change(calls), stepUpAsked));
      return true;
    } catch (error) {
      if (alive) problem = securityProblem(error);
      return false;
    } finally {
      if (alive) {
        working = false;
        void load();
      }
    }
  }

  async function add(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const named = label.trim();
    if (named && (await changing((calls) => calls.addPasskey(named))) && alive) {
      label = m.passkeys_default_name();
    }
  }

  async function rename(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const shown = renaming;
    const named = shown?.label.trim();
    if (!shown || !named) return;
    if ((await changing((calls) => calls.renamePasskey(shown.id, named))) && alive) {
      renaming = undefined;
    }
  }
</script>

<section
  {@attach revealed}
  class="grid gap-3 border-t pt-4"
  aria-labelledby="{uid}-title"
  data-testid="passkeys"
>
  <div class="grid min-w-0 gap-0.5">
    <h3 id="{uid}-title" class="font-medium">{m.passkeys_title()}</h3>
    <p class="text-xs text-muted-foreground">{m.passkeys_intro()}</p>
  </div>

  <p class="text-sm text-destructive empty:hidden" role="alert" data-testid="passkeys-problem">
    {problem}
  </p>

  {#if supported}
    <form class="flex min-w-0 flex-wrap items-end gap-2" onsubmit={(event) => void add(event)}>
      <div class="grid min-w-0 flex-1 gap-1.5">
        <Label for="{uid}-name">{m.passkeys_name()}</Label>
        <Input
          id="{uid}-name"
          bind:value={label}
          maxlength={NAMES.passkeyLabelMaxChars}
          required
          data-testid="passkey-name"
          class="roomy:h-touch roomy:text-base"
        />
      </div>
      <Button type="submit" class="roomy:min-h-touch" disabled={working} data-testid="passkey-add">
        {working && !renaming ? m.passkeys_adding() : m.passkeys_add()}
      </Button>
    </form>
  {:else}
    <p class="text-sm text-muted-foreground" data-testid="passkeys-unsupported">
      {m.passkeys_unsupported()}
    </p>
  {/if}

  {#if unread}
    <div class="flex min-h-8 items-center gap-3 roomy:min-h-touch">
      <p class="min-w-0 flex-1 text-sm" role="alert">{m.app_problem_load()}</p>
      <Button variant="outline" class="roomy:min-h-touch" onclick={() => void load()}>
        {m.app_retry()}
      </Button>
    </div>
  {:else if passkeys === undefined}
    <p class="text-sm text-muted-foreground">{m.app_loading()}</p>
  {:else if passkeys.length === 0}
    <p class="text-sm text-muted-foreground" data-testid="passkeys-none">{m.passkeys_none()}</p>
  {:else}
    <ul class="grid gap-2">
      {#each passkeys as passkey (passkey.id)}
        <li class="flex min-h-8 items-center gap-3 roomy:min-h-touch" data-testid="passkey">
          {#if renaming?.id === passkey.id}
            <form
              class="flex min-w-0 flex-1 flex-wrap items-center gap-2"
              onsubmit={(event) => void rename(event)}
            >
              <Input
                bind:value={renaming.label}
                maxlength={NAMES.passkeyLabelMaxChars}
                required
                aria-label={m.passkeys_rename_label({ name: passkey.label })}
                data-testid="passkey-rename-field"
                class="min-w-0 flex-1 roomy:h-touch roomy:text-base"
              />
              <Button type="submit" class="roomy:min-h-touch" disabled={working}>
                {m.passkeys_save()}
              </Button>
              <Button
                variant="outline"
                class="roomy:min-h-touch"
                onclick={() => {
                  renaming = undefined;
                }}
              >
                {m.shared_cancel()}
              </Button>
            </form>
          {:else}
            <span class="grid min-w-0 flex-1">
              <span class="truncate" data-testid="passkey-label">{passkey.label}</span>
              <span class="truncate text-xs text-muted-foreground">
                {m.passkeys_added_on({ date: dates.format(passkey.createdAt) })}
                {#if passkey.lastUsedAt !== undefined}
                  · {m.passkeys_last_used({ date: dates.format(passkey.lastUsedAt) })}
                {/if}
                {#if passkey.backedUp}
                  · {m.passkeys_synced()}
                {/if}
              </span>
            </span>
            <Button
              variant="outline"
              class="roomy:min-h-touch"
              disabled={working}
              aria-label="{m.passkeys_rename()}: {passkey.label}"
              onclick={() => {
                renaming = { id: passkey.id, label: passkey.label };
              }}
            >
              {m.passkeys_rename()}
            </Button>
            <Button
              variant="outline"
              class="roomy:min-h-touch"
              disabled={working}
              aria-label="{m.passkeys_remove()}: {passkey.label}"
              data-testid="passkey-remove"
              onclick={() => {
                removing = passkey;
                asking = true;
              }}
            >
              {m.passkeys_remove()}
            </Button>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</section>

<ConfirmDialog
  bind:open={asking}
  title={m.passkeys_remove_title({ name: removing?.label ?? '' })}
  description={m.passkeys_remove_info()}
  confirmLabel={m.passkeys_remove()}
  destructive
  onConfirm={() => {
    const gone = removing;
    if (gone) void changing((calls) => calls.removePasskey(gone.id));
  }}
/>

<StepUpDialog
  {prompt}
  ways={async () => (await security()).stepUpState()}
  onPassword={confirmPassword}
  onPasskey={() => signedIn(async () => (await security()).stepUpWithPasskey())}
  describe={securityProblem}
/>
