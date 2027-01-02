/**
 * What the operator console has just changed of the people it searches for. A search that
 * was under way at a change may answer with what was there before it, so its people are
 * taken with every change made since it was asked. Nothing here is drawn.
 */
import type { OperatorUserSummary } from './backend.ts';

interface SubjectChange {
  seq: number;
  erased?: true;
  suspensionSeq?: number;
  processingSuspendedAt?: number | null;
  processingSuspendedReason?: string | null;
  emailVerifiedSeq?: number;
  emailVerifiedAt?: number;
  adminSeq?: number;
  isAdmin?: boolean;
}

export class SubjectChanges {
  #seq = 0;
  readonly #last = new Map<string, SubjectChange>();

  /** The number of the last change, for a search to note as it is asked. */
  get seq(): number {
    return this.#seq;
  }

  #note(userId: string, changeAt: (seq: number) => Omit<SubjectChange, 'seq'>): void {
    const seq = ++this.#seq;
    this.#last.set(userId, { ...this.#last.get(userId), seq, ...changeAt(seq) });
  }

  suspended(
    userId: string,
    to: { processingSuspendedAt: number | null; processingSuspendedReason: string | null },
  ): void {
    this.#note(userId, (seq) => ({ suspensionSeq: seq, ...to }));
  }

  emailVerified(userId: string, emailVerifiedAt: number): void {
    this.#note(userId, (seq) => ({ emailVerifiedSeq: seq, emailVerifiedAt }));
  }

  adminSet(userId: string, isAdmin: boolean): void {
    this.#note(userId, (seq) => ({ adminSeq: seq, isAdmin }));
  }

  erased(userId: string): void {
    this.#note(userId, () => ({ erased: true }));
  }

  /** `users` as a search asked at `since` answered, with what was changed after that. */
  reconcile(users: readonly OperatorUserSummary[], since: number): OperatorUserSummary[] {
    if (this.#seq === since) return [...users];
    const reconciled: OperatorUserSummary[] = [];
    for (const user of users) {
      const change = this.#last.get(user.id);
      if (!change || change.seq <= since) {
        reconciled.push(user);
        continue;
      }
      if (change.erased) continue;
      const next: OperatorUserSummary = { ...user };
      if (change.suspensionSeq !== undefined && change.suspensionSeq > since) {
        next.processingSuspendedAt = change.processingSuspendedAt ?? null;
        next.processingSuspendedReason = change.processingSuspendedReason ?? null;
      }
      if (change.emailVerifiedSeq !== undefined && change.emailVerifiedSeq > since) {
        next.emailVerifiedAt = user.emailVerifiedAt ?? change.emailVerifiedAt ?? null;
      }
      if (
        change.adminSeq !== undefined &&
        change.adminSeq > since &&
        change.isAdmin !== undefined
      ) {
        next.isAdmin = change.isAdmin;
      }
      reconciled.push(next);
    }
    return reconciled;
  }
}
