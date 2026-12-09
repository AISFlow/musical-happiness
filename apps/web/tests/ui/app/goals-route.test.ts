/** The goals of a workspace: `/w/{workspace}/goals`, and `/w/{workspace}/goals/{goal}` with one selected. */
import { describe, expect, it } from 'vitest';

import {
  parseRoute,
  routePath,
  settled,
  shownContainerId,
  workspaceIdOf,
} from '../../../src/app/route-path.ts';

const GOALS = { kind: 'goals', workspaceId: 'w1' } as const;
const GOAL = { kind: 'goals', workspaceId: 'w1', goalId: 'g1' } as const;

describe('the goals route', () => {
  it('reads the goals, and the goal selected, under the base path', () => {
    expect(parseRoute('/w/w1/goals', '')).toEqual(GOALS);
    expect(parseRoute('/app/w/w1/goals/', 'app')).toEqual(GOALS);
    expect(parseRoute('/w/w1/goals/g1', '')).toEqual(GOAL);
  });

  it('takes no deeper address under the goals', () => {
    for (const path of ['/w/w1/goals/g1/key-results', '/w/w1/goals/g1/checkins/c1']) {
      expect(parseRoute(path, ''), path).toEqual({ kind: 'unknown' });
    }
  });

  it('writes the address, escaping each identifier, and reads it back the same', () => {
    expect(routePath(GOALS, '')).toBe('/w/w1/goals');
    expect(routePath(GOAL, '')).toBe('/w/w1/goals/g1');
    const odd = { kind: 'goals', workspaceId: 'w 1', goalId: 'g/1' } as const;
    const path = routePath(odd, 'app');
    expect(path).toBe('/app/w/w%201/goals/g%2F1');
    expect(parseRoute(path, 'app')).toEqual(odd);
  });

  it('settles the goals with the goal selected, and none for an empty one', () => {
    expect(settled(GOAL)).toEqual(GOAL);
    expect(settled({ kind: 'goals', workspaceId: 'w1', goalId: '' })).toEqual(GOALS);
  });

  it('belongs to its workspace, and shows no container behind it', () => {
    expect(workspaceIdOf(GOAL)).toBe('w1');
    expect(shownContainerId(GOAL)).toBeUndefined();
  });
});
