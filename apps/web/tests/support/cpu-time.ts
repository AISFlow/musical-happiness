/**
 * How long a piece of work keeps the processor, for tests that bound a reading's time.
 * The clock on the wall also counts the time the test's thread waits while the other
 * test workers, or anything else on the machine, have the processors; this thread's own
 * processor time does not, so a bound on it holds on a busy machine too.
 */

/** The fewest milliseconds of this thread's processor time that `work` took in three runs. */
export function cpuMilliseconds(work: () => void): number {
  let fewest = Infinity;
  for (let run = 0; run < 3; run += 1) {
    const before = process.threadCpuUsage();
    work();
    const { user, system } = process.threadCpuUsage(before);
    fewest = Math.min(fewest, (user + system) / 1000);
  }
  return fewest;
}
