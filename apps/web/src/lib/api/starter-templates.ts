/**
 * Lazy server client for 1-click atomic `EDU`, `IRB`, and `TEAM` workspace starter templates.
 */
import type { Container, ContainerVisibility } from '../logic/wire.ts';
import type { BoardForm } from '../state/board-form-types.ts';
import type {
  StarterTemplateCreated,
  StarterTemplatePreset,
  StarterTemplates,
} from '../state/wiki-revisions-types.ts';

import { containerOf, type Schemas } from './convert.ts';
import type { Http } from './http.ts';
import { underWorkspace } from './requests.ts';

export class ServerStarterTemplates implements StarterTemplates {
  readonly #http: Http;
  readonly #learn: (containers: readonly { id: string; workspaceId: string }[]) => void;

  constructor(
    http: Http,
    learn: (containers: readonly { id: string; workspaceId: string }[]) => void,
  ) {
    this.#http = http;
    this.#learn = learn;
  }

  async create(
    workspaceId: string,
    preset: StarterTemplatePreset,
    visibility?: ContainerVisibility,
  ): Promise<StarterTemplateCreated> {
    const body: Schemas['CreateStarterTemplateRequest'] = {
      preset,
      ...(visibility ? { visibility } : {}),
    };
    const raw = await this.#http.request<Schemas['StarterTemplateCreated']>(
      underWorkspace('/starter-templates'),
      { workspaceId },
      { method: 'POST', json: body },
    );
    this.#learn(raw.containers);
    const containers: Container[] = raw.containers.map(containerOf);
    return {
      preset: raw.preset,
      containers,
      form: (raw.form as unknown as BoardForm | null | undefined) ?? null,
    };
  }
}
