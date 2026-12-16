/**
 * Runs the unit tests once per time zone.
 *
 *   node tools/test-zones.ts [--zone <TZ[,TZ...]>]... [arguments for vitest]
 *
 * Dates are where code quietly depends on the machine it runs on: a test
 * that passes in Seoul can fail in Kiritimati. The three zones are UTC
 * itself, a zone east of it, and the one furthest east (UTC+14), where a
 * local day lies almost entirely on the previous UTC day.
 *
 * Without `--zone` or `FVOCI_TEST_ZONES`, all three zones run sequentially.
 * CI sets `FVOCI_TEST_ZONES` to run one zone per matrix shard; any empty or
 * unknown zone fails closed.
 */
import { spawnSync } from 'node:child_process';
import { realpathSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const ZONES = ['UTC', 'Asia/Seoul', 'Pacific/Kiritimati'] as const;
export type TestZone = (typeof ZONES)[number];

const KNOWN_ZONES: ReadonlySet<string> = new Set(ZONES);
const ENV_VARIABLE = 'FVOCI_TEST_ZONES';

export interface ZoneRunOptions {
  readonly zones: readonly TestZone[];
  readonly vitestArgs: readonly string[];
}

/** Parses and validates a comma-separated list of test time zones, failing closed on empty/unknown input. */
export function parseZones(raw: string, source: string): TestZone[] {
  const parts = raw.split(',');
  if (raw.trim() === '' || parts.some((part) => part.trim() === '')) {
    throw new Error(
      `${source} is ${JSON.stringify(raw)}: expected one or more of ${ZONES.join(', ')}`,
    );
  }
  const selected: TestZone[] = [];
  for (const part of parts) {
    const zone = part.trim();
    if (!KNOWN_ZONES.has(zone)) {
      throw new Error(
        `${source} has unknown time zone ${JSON.stringify(zone)}: expected ${ZONES.join(', ')}`,
      );
    }
    if (!selected.includes(zone as TestZone)) selected.push(zone as TestZone);
  }
  return selected;
}

/**
 * Resolves the zones to run and remaining Vitest CLI arguments from `argv` and `env`.
 * `--zone` overrides `FVOCI_TEST_ZONES`; omitting both runs every zone in `ZONES`.
 */
export function resolveZoneRun(
  argv: readonly string[],
  env: NodeJS.ProcessEnv = process.env,
): ZoneRunOptions {
  const cliZones: TestZone[] = [];
  const vitestArgs: string[] = [];
  let sawZoneFlag = false;
  let passthrough = false;

  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index] ?? '';
    if (passthrough) {
      vitestArgs.push(arg);
      continue;
    }
    if (arg === '--') {
      passthrough = true;
      vitestArgs.push(arg);
      continue;
    }
    if (arg === '--zone' || arg.startsWith('--zone=')) {
      sawZoneFlag = true;
      let raw: string | undefined;
      if (arg.startsWith('--zone=')) {
        raw = arg.slice('--zone='.length);
      } else {
        const next = argv[index + 1];
        if (next === undefined || next.startsWith('-')) {
          throw new Error(`--zone requires a value: expected one or more of ${ZONES.join(', ')}`);
        }
        raw = next;
        index += 1;
      }
      for (const zone of parseZones(raw, '--zone')) {
        if (!cliZones.includes(zone)) cliZones.push(zone);
      }
      continue;
    }
    vitestArgs.push(arg);
  }

  if (sawZoneFlag) return { zones: cliZones, vitestArgs };
  const fromEnv = env[ENV_VARIABLE];
  if (fromEnv !== undefined) {
    return { zones: parseZones(fromEnv, ENV_VARIABLE), vitestArgs };
  }
  return { zones: [...ZONES], vitestArgs };
}

function main(): void {
  let options: ZoneRunOptions;
  try {
    options = resolveZoneRun(process.argv.slice(2), process.env);
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  }

  const vitest = path.resolve(import.meta.dirname, '../node_modules/vitest/vitest.mjs');
  const failed: TestZone[] = [];
  for (const zone of options.zones) {
    console.log(`\n=== TZ=${zone} ===`);
    const result = spawnSync(process.execPath, [vitest, 'run', ...options.vitestArgs], {
      cwd: path.resolve(import.meta.dirname, '..'),
      env: { ...process.env, TZ: zone },
      stdio: 'inherit',
    });
    if (result.error) {
      console.error(result.error.message);
      failed.push(zone);
    } else if (result.status !== 0) {
      failed.push(zone);
    }
  }

  if (failed.length > 0) {
    console.error(`\ntests failed under: ${failed.join(', ')}`);
    process.exit(1);
  }
  console.log(`\ntests passed under: ${options.zones.join(', ')}`);
}

/**
 * Whether `entryPath` (`process.argv[1]`) directly executes `moduleUrl`.
 * Uses `realpathSync` instead of `import.meta.main`, which is `undefined` on Node 24.0–24.1.
 */
export function isDirectEntry(
  entryPath: string | undefined,
  moduleUrl: string = import.meta.url,
): boolean {
  if (!entryPath) return false;
  const modulePath = fileURLToPath(moduleUrl);
  try {
    return realpathSync(entryPath) === realpathSync(modulePath);
  } catch {
    return path.resolve(entryPath) === path.resolve(modulePath);
  }
}

if (isDirectEntry(process.argv[1])) main();
