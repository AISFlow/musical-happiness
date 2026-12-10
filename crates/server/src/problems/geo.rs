//! The descriptions of the reasons of what the server fetches for people: the Google
//! Maps geo proxy, and the reader of a workspace.

use crate::error::Reason;

/// The descriptions of the reasons of the Google Maps geo proxy.
pub(super) fn describe_geo(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::ExternalGeoDisabled => {
            "Status 403 from `searchTripPlaces`, `computeTripRoute`, and `getTripStaticMap`: \
             external geo proxy requests are turned off for this trip (`allowExternalGeo`) or \
             by the organization's administrators (`putOrgGeoSettings`). In a user's personal \
             space `allowExternalGeo` defaults to off until turned on explicitly. Nothing was \
             sent to Google Maps."
        }
        Reason::GeoNotConfigured => {
            "Status 503 from `searchTripPlaces`, `computeTripRoute`, and `getTripStaticMap`: \
             neither the organization (`putOrgGeoSettings`) nor the server's operator \
             (`FVOCI_GOOGLE_MAPS_API_KEY`) configured a Google Maps API key. Nothing was sent."
        }
        Reason::GeoKeyUnreadable => {
            "Status 503 from `searchTripPlaces`, `computeTripRoute`, and `getTripStaticMap`: \
             the organization's sealed Google Maps API key could not be opened with the \
             server's current `FVOCI_SECRET_KEY`. The operator's key is not used in its place. \
             An administrator stores the key again."
        }
        Reason::GeoRateLimited => {
            "Status 429 from `searchTripPlaces`, `computeTripRoute`, and `getTripStaticMap`: \
             the user (`geo_requests_per_user_hour`) or organization \
             (`geo_requests_per_org_hour`) reached the hourly limit for the operator's Google \
             Maps API key. `Retry-After` says when there is room again."
        }
        Reason::GeoUnavailable => {
            "Status 503 from `searchTripPlaces`, `computeTripRoute`, and `getTripStaticMap`: \
             Google Maps Platform could not be reached, did not answer in time, or returned \
             an invalid response. Try again later."
        }
        _ => return None,
    })
}

/// The descriptions of the reasons of the reader of a workspace, which fetches the pages
/// and feeds its members name.
pub(super) fn describe_reader(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::ReaderUrlRefused => {
            "Status 400, clipping a page or subscribing to a feed (`clipReaderUrl`, \
             `createReaderFeed`): its `url` is not one the reader fetches. It is a URL of at \
             most 2048 characters, `https` (an `http` one is fetched as `https`), with no \
             user or password, and its host is, and resolves only to, public addresses: no \
             loopback, private network, link-local (cloud metadata among them) or other \
             special address. Each redirect is held to the same, before it is followed."
        }
        Reason::ReaderFetchFailed => {
            "Status 422, clipping a page or subscribing to a feed: the reader could not read \
             it. It did not answer within 10 seconds, redirected more than 3 times, sent \
             more than 5 MiB or a compressed body, answered with an error, or sent what is \
             no HTML page (a clip) or no RSS or Atom feed (a subscription). The `detail` \
             names which."
        }
        Reason::BookmarkUrlRefused => {
            "Status 400 from `unfurlBookmark`: `url` is not a valid `http://` or `https://` \
             URL of at most 2048 characters without credentials, or its host (or a redirect \
             hop) resolves to a loopback, private-network, link-local, metadata, or other \
             non-public IP address."
        }
        Reason::BookmarkFetchFailed => {
            "Status 422 from `unfurlBookmark`: the target page did not respond within 5 \
             seconds, redirected more than 3 times, exceeded 1 MiB, sent a compressed or \
             non-HTML body, or answered with a non-2xx HTTP status."
        }
        Reason::BookmarkEgressDisabled => {
            "Status 403 from `unfurlBookmark`: external web preview unfurling is refused for \
             `diary` containers and personal spaces so zero outbound network traffic leaves \
             private personal notes."
        }
        _ => return None,
    })
}
