/**
 * Booking pages of office hours: what a member hosts (`Bookings`, through the
 * backend's `bookings`), and what whoever holds a page's address reads and
 * books there without an account (`PublicBookings`).
 */

/** A window of the week a page offers slots in: `HH:MM` to `HH:MM` of one weekday, 1 for Monday. */
export interface BookingWindow {
  weekday: number;
  start: string;
  end: string;
  /** The minutes kept free of the host's other bookings before each slot; none where left out. */
  bufferBeforeMinutes?: number | undefined;
  /** The minutes kept free after each slot; none where left out. */
  bufferAfterMinutes?: number | undefined;
  /** The bookings from which on a day offers no more; as many as fit where left out. */
  maxBookingsPerDay?: number | undefined;
}

/** What a page is: what its guests read, and when it offers slots. */
export interface BookingPageSettings {
  title: string;
  description: string;
  /** The IANA time zone its windows are in. */
  timeZone: string;
  windows: BookingWindow[];
  slotMinutes: number;
  /** How many days ahead it books, today among them. */
  daysAhead: number;
  /** Whether its address offers slots. */
  enabled: boolean;
}

/** A page as its host reads it, with the secret of its address. */
export interface BookingPage extends BookingPageSettings {
  id: string;
  boardId: string;
  hostId: string;
  /** The secret of its address, `/book/{token}`. */
  token: string;
  createdAt: number;
  updatedAt: number;
}

/** A slot booked through a page, as its host reads it. */
export interface BookedSlot {
  id: string;
  pageId: string;
  slotStart: number;
  slotEnd: number;
  guestName: string;
  guestEmail: string;
  note: string;
  /** The card it became on the page's board. */
  cardId: string;
  status: 'booked' | 'cancelled';
  createdAt: number;
}

export interface Bookings {
  /** The pages the reader hosts in the workspace, the oldest first. */
  list(workspaceId: string): Promise<BookingPage[]>;
  create(workspaceId: string, boardId: string, settings: BookingPageSettings): Promise<BookingPage>;
  update(
    workspaceId: string,
    pageId: string,
    patch: Partial<BookingPageSettings>,
  ): Promise<BookingPage>;
  remove(workspaceId: string, pageId: string): Promise<void>;
  /** Gives the page a new address; the one before opens nothing. */
  rotate(workspaceId: string, pageId: string): Promise<BookingPage>;
  /** The slots booked through the page, the latest first. */
  slots(workspaceId: string, pageId: string): Promise<BookedSlot[]>;
  cancel(workspaceId: string, pageId: string, slotId: string): Promise<BookedSlot>;
}

/** The calls of booking pages, which the server's backend fetches as their own chunk the first time. */
export interface BookingsOfBackend {
  readonly bookings?: () => Promise<Bookings>;
}

/** A slot a page offers: its start and end, in milliseconds since the epoch. */
export interface OpenSlot {
  start: number;
  end: number;
}

/** A page as whoever holds its address reads it. */
export interface PublicBookingPage {
  title: string;
  description: string;
  timeZone: string;
  slotMinutes: number;
  /** The slots it offers from now on, the earliest first. */
  slots: OpenSlot[];
}

/** Who books a slot, and what they tell the host. */
export interface BookingClaim {
  slotStart: number;
  name: string;
  email: string;
  note: string;
}

/** The slot booked, and the page's time zone. */
export interface BookingClaimed {
  /** The booking's identifier, which opens nothing: what its calendar event is told apart by. */
  id: string;
  slotStart: number;
  slotEnd: number;
  timeZone: string;
}

export interface PublicBookings {
  /** The page; 404 for an address that offers no slots. */
  read(token: string, signal?: AbortSignal): Promise<PublicBookingPage>;
  /** Books a slot; 409 `slot_taken` for one booked first, 400 `slot_not_offered` for one gone. */
  claim(token: string, claim: BookingClaim): Promise<BookingClaimed>;
}
