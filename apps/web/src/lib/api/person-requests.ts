/**
 * The calls of the server backend for the person signed in, beside those of `JournalRequests`:
 * the people of a workspace, their own settings and the state of their screens, and what is
 * theirs today. `ServerBackend` (`backend.ts`) adds the rest.
 */
import type {
  AccountSettings,
  AccountSettingsPatch,
  AccountToday,
  User,
  WorkspaceToday,
} from '../state/backend.ts';

import { settingsChangeOf, settingsOf, todayCardOf, userOf, type Schemas } from './convert.ts';
import { todayUnitOf } from './course-schedules.ts';
import type { Http } from './http.ts';
import { JournalRequests } from './journal-requests.ts';
import { underWorkspace } from './requests.ts';

export class PersonRequests extends JournalRequests {
  readonly #http: Http;

  constructor(http: Http) {
    super(http);
    this.#http = http;
  }

  async users(workspaceId: string): Promise<User[]> {
    const users = await this.#http.request<Schemas['User'][]>(underWorkspace('/users'), {
      workspaceId,
    });
    return users.map(userOf);
  }

  async searchUsers(workspaceId: string, query: string): Promise<User[]> {
    const users = await this.#http.request<Schemas['User'][]>(
      underWorkspace('/users'),
      { workspaceId },
      { query: { search: query } },
    );
    return users.map(userOf);
  }

  async settings(): Promise<AccountSettings> {
    return settingsOf(
      await this.#http.request<Schemas['UserSettings']>('/api/v1/users/me/settings'),
    );
  }

  async patchSettings(patch: AccountSettingsPatch): Promise<AccountSettings> {
    const settings = await this.#http.request<Schemas['UserSettings']>(
      '/api/v1/users/me/settings',
      {},
      { method: 'PATCH', json: settingsChangeOf(patch) },
    );
    return settingsOf(settings);
  }

  async screenState(): Promise<Record<string, string>> {
    return this.#http.request<Record<string, string>>('/api/v1/users/me/client-state');
  }

  async patchScreenState(updated: Record<string, string>, deleted: string[] = []): Promise<void> {
    const patch: Schemas['ClientStatePatch'] = {
      updatedFields: updated,
      deletedFields: deleted,
    };
    await this.#http.request('/api/v1/users/me/client-state', {}, { method: 'PATCH', json: patch });
  }

  async accountToday(): Promise<AccountToday> {
    const today = await this.#http.request<Schemas['AccountToday']>('/api/v1/users/me/today');
    // What the hub changes of these (a card done) is asked for under the space each is in.
    this.learnPlaces([
      ...today.cards.map(({ boardId: id, workspace }) => ({ id, ...workspace })),
      ...today.units.map(({ courseId: id, workspace }) => ({ id, ...workspace })),
      ...today.trips.map(({ containerId: id, workspace }) => ({ id, ...workspace })),
    ]);
    return { ...today, cards: today.cards.map(todayCardOf), units: today.units.map(todayUnitOf) };
  }
  async workspaceToday(workspaceId: string): Promise<WorkspaceToday> {
    const today = await this.#http.request<Schemas['WorkspaceToday']>(underWorkspace('/today'), {
      workspaceId,
    });
    return { ...today, cards: today.cards.map(todayCardOf), units: today.units.map(todayUnitOf) };
  }
}
