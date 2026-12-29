/** Answers that come when a test says so, to put them in the order it is about. */

export interface Held<T> {
  promise: Promise<T>;
  answer: (value: T) => void;
  refuse: (error: unknown) => void;
}

/** A promise the test answers or refuses itself. */
export function held<T>(): Held<T> {
  let answer: (value: T) => void = () => undefined;
  let refuse: (error: unknown) => void = () => undefined;
  const promise = new Promise<T>((resolve, reject) => {
    answer = resolve;
    refuse = reject;
  });
  return { promise, answer, refuse };
}

/** Holds the next call of a spied method until the test answers or refuses it. */
export function holdNext<T>(spy: {
  mockImplementationOnce: (call: () => Promise<T>) => unknown;
}): Held<T> {
  const next = held<T>();
  spy.mockImplementationOnce(() => next.promise);
  return next;
}
