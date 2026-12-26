/**
 * A copy of a view, and what it came to as a live region says it: that it is on
 * the clipboard, or that the browser refused it. The words go after a while.
 *
 * A text may take a while to be read (the names of files, what writes a table),
 * and the browser puts each copy on the clipboard as its text arrives. The copy
 * asked for last is the one that is to stay there: an earlier one, of whichever
 * control, whose text arrives later is given up without a word.
 */

/** Counts the copies asked for, of every control: the last one's number is the highest. */
let asked = 0;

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

  /** Puts `text` on the clipboard by `write`, which is called at once, within the press, and says how it ends. */
  async copy(
    text: Promise<string>,
    write: (text: Promise<string>) => Promise<void>,
    words: CopyWords,
  ): Promise<void> {
    this.stop();
    const turn = this.#turn;
    asked += 1;
    const mine = asked;
    const read = text.then((ready) => {
      if (mine !== asked) throw new Error('another copy was asked for since');
      return ready;
    });
    const outcome = await write(read).then(
      () => words.copied,
      () => words.refused,
    );
    if (turn !== this.#turn || mine !== asked) return;
    this.said = outcome;
    this.#timer = setTimeout(() => {
      this.said = '';
    }, SHOWN_FOR);
  }

  /** Says nothing more: another copy was asked for here, or what shows the words is gone. */
  stop(): void {
    this.#turn += 1;
    clearTimeout(this.#timer);
    this.said = '';
  }
}
