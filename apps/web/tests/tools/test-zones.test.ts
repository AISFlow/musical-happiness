/**
 * Time-zone selection and fail-closed validation for `tools/test-zones.ts`,
 * plus parity with the CI `web-unit` matrix in `.github/workflows/ci.yml`.
 */
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, symlinkSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

import { describe, expect, it } from 'vitest';

import { isDirectEntry, parseZones, resolveZoneRun, ZONES } from '../../tools/test-zones.ts';

import { WEB_ROOT } from './link-pages.ts';

const CLI_TIMEOUT_MS = 15_000;

describe('test-zones selection and fail-closed validation', () => {
  it('defaults to all three zones when neither --zone nor FVOCI_TEST_ZONES is set', () => {
    expect(resolveZoneRun([], {})).toEqual({
      zones: [...ZONES],
      vitestArgs: [],
    });
    expect(resolveZoneRun(['--project', 'logic', 'tests/tools/'], {})).toEqual({
      zones: [...ZONES],
      vitestArgs: ['--project', 'logic', 'tests/tools/'],
    });
  });

  it('selects validated zones from FVOCI_TEST_ZONES and deduplicates in order', () => {
    expect(resolveZoneRun([], { FVOCI_TEST_ZONES: 'Asia/Seoul' })).toEqual({
      zones: ['Asia/Seoul'],
      vitestArgs: [],
    });
    expect(
      resolveZoneRun(['tests/tools/'], {
        FVOCI_TEST_ZONES: 'Pacific/Kiritimati, UTC, Pacific/Kiritimati',
      }),
    ).toEqual({
      zones: ['Pacific/Kiritimati', 'UTC'],
      vitestArgs: ['tests/tools/'],
    });
  });

  it('supports --zone <TZ>, --zone=<TZ>, repeated --zone flags, and overrides FVOCI_TEST_ZONES', () => {
    expect(
      resolveZoneRun(['--zone', 'UTC', 'tests/tools/'], { FVOCI_TEST_ZONES: 'Asia/Seoul' }),
    ).toEqual({
      zones: ['UTC'],
      vitestArgs: ['tests/tools/'],
    });
    expect(
      resolveZoneRun(
        ['--zone=Asia/Seoul', '--zone', 'Pacific/Kiritimati', '--project', 'logic'],
        {},
      ),
    ).toEqual({
      zones: ['Asia/Seoul', 'Pacific/Kiritimati'],
      vitestArgs: ['--project', 'logic'],
    });
    expect(resolveZoneRun(['--zone=UTC,Asia/Seoul', '--', '--zone', 'ignored'], {})).toEqual({
      zones: ['UTC', 'Asia/Seoul'],
      vitestArgs: ['--', '--zone', 'ignored'],
    });
  });

  it('fails closed on empty, trailing-comma, or unknown time zones in env or CLI flags', () => {
    for (const bad of [
      '',
      '   ',
      ',',
      'UTC,',
      ',UTC',
      'UTC,,Asia/Seoul',
      'utc',
      'America/New_York',
    ]) {
      expect(() => parseZones(bad, 'FVOCI_TEST_ZONES'), bad).toThrow(/FVOCI_TEST_ZONES/);
      expect(() => resolveZoneRun([], { FVOCI_TEST_ZONES: bad }), bad).toThrow(/FVOCI_TEST_ZONES/);
      expect(() => resolveZoneRun([`--zone=${bad}`], {}), bad).toThrow(/--zone/);
    }
    expect(() => resolveZoneRun(['--zone'], {})).toThrow(/--zone requires a value/);
    expect(() => resolveZoneRun(['--zone', '--project', 'logic'], {})).toThrow(
      /--zone requires a value/,
    );
  });

  it('detects direct CLI invocation without relying on Node 24.2+ import.meta.main', () => {
    const script = path.join(WEB_ROOT, 'tools/test-zones.ts');
    const codeWithoutComments = readFileSync(script, 'utf8')
      .replace(/\/\*[\s\S]*?\*\//g, '')
      .replace(/\/\/.*$/gm, '');
    expect(codeWithoutComments).not.toContain('import.meta.main');

    expect(isDirectEntry(script)).toBe(true);
    expect(isDirectEntry(path.relative(process.cwd(), script))).toBe(true);
    expect(isDirectEntry(undefined)).toBe(false);
    expect(isDirectEntry('')).toBe(false);
    expect(isDirectEntry(path.join(WEB_ROOT, 'vite.config.ts'))).toBe(false);

    const dir = mkdtempSync(path.join(tmpdir(), 'test-zones-entry-'));
    try {
      const link = path.join(dir, 'test-zones-link.ts');
      symlinkSync(script, link);
      expect(isDirectEntry(link)).toBe(true);

      const viaLink = spawnSync(process.execPath, [link, '--zone', 'Mars/Olympus'], {
        cwd: WEB_ROOT,
        encoding: 'utf8',
        timeout: CLI_TIMEOUT_MS,
      });
      expect(viaLink.error).toBeUndefined();
      expect(viaLink.status).toBe(1);
      expect(viaLink.stderr).toContain('unknown time zone');
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it('exits non-zero from the CLI when given an unknown or empty zone', () => {
    const script = path.join(WEB_ROOT, 'tools/test-zones.ts');
    const badCli = spawnSync(process.execPath, [script, '--zone', 'Mars/Olympus'], {
      cwd: WEB_ROOT,
      encoding: 'utf8',
      timeout: CLI_TIMEOUT_MS,
    });
    expect(badCli.error).toBeUndefined();
    expect(badCli.status).toBe(1);
    expect(badCli.stderr).toContain('unknown time zone');

    const emptyEnv = spawnSync(process.execPath, [script], {
      cwd: WEB_ROOT,
      env: { ...process.env, FVOCI_TEST_ZONES: '' },
      encoding: 'utf8',
      timeout: CLI_TIMEOUT_MS,
    });
    expect(emptyEnv.error).toBeUndefined();
    expect(emptyEnv.status).toBe(1);
    expect(emptyEnv.stderr).toContain('FVOCI_TEST_ZONES');
  });

  it('matches every time zone in the CI web-unit matrix', () => {
    const workflow = readFileSync(path.join(WEB_ROOT, '../../.github/workflows/ci.yml'), 'utf8');
    const job = /\n {2}web-unit:\n[\s\S]*?\n {2}[a-z-]+:\n/.exec(workflow)?.[0] ?? '';
    const matrix =
      /tz: \[([^\]]+)\]/
        .exec(job)?.[1]
        ?.split(',')
        .map((item) => item.trim()) ?? [];
    expect(matrix).toEqual([...ZONES]);
    expect(job).toContain('FVOCI_TEST_ZONES: ${{ matrix.tz }}');
  });
});
