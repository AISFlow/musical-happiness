/**
 * What the last copy of a view came to, as a live region says it: that it is on
 * the clipboard, or that the browser refused it. The words go after a while, and
 * those of a copy asked for later take the place of an earlier one's, however
 * late the earlier one ends.
 */

/** How long the words stay, in milliseconds: long enough to read a refusal. */
const SHOWN_FOR = 4000;

export interface CopyWords {
  copied: string;
  refused: string;
}

export class CopyStatus {
  /** The words to say; empty while there are none. */
  said = $state('');
  #turn = 0;
  #timer: ReturnType<typeof setTimeout> | undefined;

  /** Says how `copying` ends, once it has. */
  async follow(copying: Promise<void>, words: CopyWords): Promise<void> {
    this.stop();
    const turn = this.#turn;
    const outcome = await copying.then(
      () => words.copied,
      () => words.refused,
    );
    if (turn !== this.#turn) return;
    this.said = outcome;
    this.#timer = setTimeout(() => {
      this.said = '';
    }, SHOWN_FOR);
  }

  /** Says nothing more: another copy was asked for, or what shows the words is gone. */
  stop(): void {
    this.#turn += 1;
    clearTimeout(this.#timer);
    this.said = '';
  }
}
