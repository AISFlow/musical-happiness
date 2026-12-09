/**
 * A step-up asked for by what the server refused (403 `step_up_required`, or
 * `passkey_step_up_required` where a passkey alone will do): the dialog
 * (`StepUpDialog.svelte`) opens, and what was refused runs once more after the reader
 * showed their password or a passkey again. Which refusal asks for which is the
 * caller's to say (`asked`), as this layer reads no server's problems.
 */

/** What a refusal asks for: any step-up, a passkey's alone, or none. */
export type StepUpAsked = 'any' | 'passkey' | undefined;

export class StepUpPrompt {
  /** Whether the dialog is open. */
  open = $state(false);
  /** Whether only a passkey will do this time. */
  passkeyOnly = $state(false);
  /** Monotonic cycle counter so stale in-flight attempts cannot settle a newer prompt. */
  turn = $state(0);
  #settle: ((stepped: boolean) => void) | undefined;

  /** Opens the dialog: true once the session stepped up, false when the reader gave up. */
  ask(passkeyOnly: boolean): Promise<boolean> {
    this.#settle?.(false);
    this.turn += 1;
    this.passkeyOnly = passkeyOnly;
    this.open = true;
    return new Promise((resolve) => {
      this.#settle = resolve;
    });
  }

  /** The session stepped up: what asked goes on. */
  stepped(): void {
    this.turn += 1;
    this.open = false;
    this.#finish(true);
  }

  /** The dialog closed; what asked gives up unless the session stepped up first. */
  closed(): void {
    this.turn += 1;
    this.open = false;
    this.#finish(false);
  }

  /**
   * Does `action`; where a refusal asks for a step-up, asks the reader for one and
   * does it once more. Rejects as `action` does, or with the refusal when the reader
   * gives up.
   */
  async retrying<T>(action: () => Promise<T>, asked: (error: unknown) => StepUpAsked): Promise<T> {
    try {
      return await action();
    } catch (error) {
      const wanted = asked(error);
      if (wanted === undefined || !(await this.ask(wanted === 'passkey'))) throw error;
      return action();
    }
  }

  #finish(stepped: boolean): void {
    const settle = this.#settle;
    this.#settle = undefined;
    settle?.(stepped);
  }
}
