/**
 * Operator plan-quote HTTP adapter (`POST /api/v1/operator/plan-quote`), kept separate
 * from `operator.ts` and loaded lazily inside `/admin`'s `loadOperatorAdmin` chunk.
 */
import type { PlanQuote, PlanQuoteRequest } from '../state/plan-types.ts';
import type { Schemas } from './convert.ts';
import type { Http } from './http.ts';

export function quoteOperatorPlan(http: Http, request: PlanQuoteRequest): Promise<PlanQuote> {
  const json: Schemas['PlanQuoteRequest'] = {
    tier: request.tier,
    billingMode: request.billingMode,
    ...(request.seats !== undefined ? { seats: request.seats } : {}),
  };
  return http.request<Schemas['PlanQuote']>(
    '/api/v1/operator/plan-quote',
    {},
    { method: 'POST', json },
  );
}
