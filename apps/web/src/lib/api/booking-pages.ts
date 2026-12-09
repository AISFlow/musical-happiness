/**
 * Booking pages of office hours on the server: what a member hosts
 * (`listBookingPages` to `cancelBookedSlot`, fetched as their own chunk the
 * first time, `ServerRequests.bookings`), and what a page's address reads and
 * books without an account (`getPublicBookingPage`, `claimBookingSlot`).
 */
import type {
  BookedSlot,
  BookingClaim,
  BookingClaimed,
  BookingPage,
  BookingPageSettings,
  Bookings,
  PublicBookingPage,
  PublicBookings,
} from '../state/booking-types.ts';

import type { Schemas } from './convert.ts';
import type { Http } from './http.ts';
import { underWorkspace } from './requests.ts';

function pageOf(page: Schemas['BookingPage']): BookingPage {
  return { ...page, description: page.description ?? '' };
}

export class ServerBookings implements Bookings {
  readonly #http: Http;

  constructor(http: Http) {
    this.#http = http;
  }

  async list(workspaceId: string): Promise<BookingPage[]> {
    const pages = await this.#http.request<Schemas['BookingPage'][]>(
      underWorkspace('/booking-pages'),
      { workspaceId },
    );
    return pages.map(pageOf);
  }

  async create(
    workspaceId: string,
    boardId: string,
    settings: BookingPageSettings,
  ): Promise<BookingPage> {
    const json: Schemas['BookingPageSettings'] = settings;
    return pageOf(
      await this.#http.request<Schemas['BookingPage']>(
        underWorkspace('/boards/{boardId}/booking-pages'),
        { workspaceId, boardId },
        { method: 'POST', json },
      ),
    );
  }

  async update(
    workspaceId: string,
    pageId: string,
    patch: Partial<BookingPageSettings>,
  ): Promise<BookingPage> {
    const json: Schemas['BookingPagePatch'] = patch;
    return pageOf(
      await this.#http.request<Schemas['BookingPage']>(
        underWorkspace('/booking-pages/{bookingPageId}'),
        { workspaceId, bookingPageId: pageId },
        { method: 'PATCH', json },
      ),
    );
  }

  async remove(workspaceId: string, pageId: string): Promise<void> {
    await this.#http.request(
      underWorkspace('/booking-pages/{bookingPageId}'),
      { workspaceId, bookingPageId: pageId },
      { method: 'DELETE' },
    );
  }

  async rotate(workspaceId: string, pageId: string): Promise<BookingPage> {
    return pageOf(
      await this.#http.request<Schemas['BookingPage']>(
        underWorkspace('/booking-pages/{bookingPageId}/rotate-token'),
        { workspaceId, bookingPageId: pageId },
        { method: 'POST' },
      ),
    );
  }

  slots(workspaceId: string, pageId: string): Promise<BookedSlot[]> {
    return this.#http.request<Schemas['BookedSlot'][]>(
      underWorkspace('/booking-pages/{bookingPageId}/slots'),
      { workspaceId, bookingPageId: pageId },
    );
  }

  cancel(workspaceId: string, pageId: string, slotId: string): Promise<BookedSlot> {
    return this.#http.request<Schemas['BookedSlot']>(
      underWorkspace('/booking-pages/{bookingPageId}/slots/{slotId}/cancel'),
      { workspaceId, bookingPageId: pageId, slotId },
      { method: 'POST' },
    );
  }
}

export class ServerPublicBookings implements PublicBookings {
  readonly #http: Http;

  constructor(http: Http) {
    this.#http = http;
  }

  read(token: string, signal?: AbortSignal): Promise<PublicBookingPage> {
    return this.#http.request<Schemas['PublicBookingPage']>(
      '/api/v1/book/{token}',
      { token },
      signal ? { signal } : {},
    );
  }

  claim(token: string, claim: BookingClaim): Promise<BookingClaimed> {
    const json: Schemas['BookingClaim'] = claim;
    return this.#http.request<Schemas['BookingClaimed']>(
      '/api/v1/book/{token}/slots',
      { token },
      { method: 'POST', json },
    );
  }
}
