/**
 * An Enter pressed before the search has answered: it goes to what is found
 * first, once it is. It is the reader's last word until then alone: another row
 * chosen, other words, the commands or a form opened, and it is let go.
 */
export class LateEnter {
  #turn = 0;

  /** Nothing is done of an Enter still waiting: the reader has gone on. */
  drop(): void {
    this.#turn += 1;
  }

  /** Does `act` with the answer, unless there is none or the reader has gone on before it. */
  wait<T>(answer: Promise<T | undefined>, act: (found: T) => void): void {
    this.drop();
    const turn = this.#turn;
    void answer.then((found) => {
      if (found !== undefined && turn === this.#turn) act(found);
    });
  }
}
