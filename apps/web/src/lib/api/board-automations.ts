/**
 * The automations of boards on the server: the operations under
 * `/w/{workspaceId}/boards/{boardId}/automations` of the contract
 * (`listBoardAutomations`, `createBoardAutomation`, `updateBoardAutomation`,
 * `enableBoardAutomation`, `disableBoardAutomation`, `deleteBoardAutomation`,
 * `listBoardAutomationRuns`, `dryRunBoardAutomations`). Fetched as its own
 * chunk the first time a board's automations are read
 * (`ServerRequests.boardAutomations`).
 */
import type {
  Automation,
  AutomationPatch,
  AutomationRun,
  AutomationSettings,
  BoardAutomations,
  DryRunRule,
} from '../state/board-automation-types.ts';

import type { Schemas } from './convert.ts';
import type { Http } from './http.ts';
import { underWorkspace } from './requests.ts';

const RULES = '/boards/{boardId}/automations';
const RULE = '/boards/{boardId}/automations/{automationId}';

export class ServerBoardAutomations implements BoardAutomations {
  readonly #http: Http;

  constructor(http: Http) {
    this.#http = http;
  }

  async list(workspaceId: string, boardId: string): Promise<Automation[]> {
    return this.#http.request<Schemas['Automation'][]>(underWorkspace(RULES), {
      workspaceId,
      boardId,
    });
  }

  async create(
    workspaceId: string,
    boardId: string,
    settings: AutomationSettings,
  ): Promise<Automation> {
    const json: Schemas['NewAutomation'] = settings;
    return this.#http.request<Schemas['Automation']>(
      underWorkspace(RULES),
      { workspaceId, boardId },
      { method: 'POST', json },
    );
  }

  async update(
    workspaceId: string,
    boardId: string,
    automationId: string,
    patch: AutomationPatch,
  ): Promise<Automation> {
    const json: Schemas['AutomationPatch'] = patch;
    return this.#http.request<Schemas['Automation']>(
      underWorkspace(RULE),
      { workspaceId, boardId, automationId },
      { method: 'PATCH', json },
    );
  }

  async setEnabled(
    workspaceId: string,
    boardId: string,
    automationId: string,
    enabled: boolean,
  ): Promise<Automation> {
    return this.#http.request<Schemas['Automation']>(
      enabled
        ? underWorkspace('/boards/{boardId}/automations/{automationId}/enable')
        : underWorkspace('/boards/{boardId}/automations/{automationId}/disable'),
      { workspaceId, boardId, automationId },
      { method: 'POST' },
    );
  }

  async remove(workspaceId: string, boardId: string, automationId: string): Promise<void> {
    await this.#http.request(
      underWorkspace(RULE),
      { workspaceId, boardId, automationId },
      { method: 'DELETE' },
    );
  }

  async runs(workspaceId: string, boardId: string, automationId: string): Promise<AutomationRun[]> {
    return this.#http.request<Schemas['AutomationRun'][]>(
      underWorkspace('/boards/{boardId}/automations/{automationId}/runs'),
      {
        workspaceId,
        boardId,
        automationId,
      },
    );
  }

  async dryRun(
    workspaceId: string,
    boardId: string,
    cardId: string,
    properties?: Record<string, unknown>,
  ): Promise<DryRunRule[]> {
    const json: Schemas['AutomationDryRunRequest'] = properties
      ? { cardId, properties }
      : { cardId };
    const answer = await this.#http.request<Schemas['AutomationDryRun']>(
      underWorkspace('/boards/{boardId}/automations/dry-run'),
      { workspaceId, boardId },
      { method: 'POST', json },
    );
    return answer.rules;
  }
}
