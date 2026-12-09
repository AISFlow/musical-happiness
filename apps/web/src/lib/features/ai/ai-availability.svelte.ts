/**
 * Reactive AI availability holder using `$state` class fields + `$derived.by`
 * (zero `$effect` state mutations, race-safe across workspace switches).
 */
import type { AiAvailability, Assistant } from '$lib/state/assistant.ts';

export class AiAvailabilityHolder {
  state = $state<'checking' | AiAvailability>('checking');
  #disposed = false;

  constructor(assistant: Assistant | undefined, workspaceId: string | undefined, enabled = true) {
    if (!enabled || !assistant || !workspaceId) {
      this.state = 'unavailable';
      return;
    }
    const query = assistant.availability
      ? assistant.availability(workspaceId)
      : assistant
          .available(workspaceId)
          .then((ok): AiAvailability => (ok ? 'available' : 'unavailable'))
          .catch((): AiAvailability => 'failed');
    void query.then((resolved) => {
      if (!this.#disposed) this.state = resolved;
    });
  }

  dispose(): void {
    this.#disposed = true;
  }
}
