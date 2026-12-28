//! The tags of the contract: the names operations are grouped under, and what each
//! group is about, in the order the document lists them.

/// The names operations are grouped under.
pub(crate) mod tag {
    pub(crate) const SYSTEM: &str = "system";
    pub(crate) const AUTH: &str = "auth";
    pub(crate) const USERS: &str = "users";
    pub(crate) const WORKSPACES: &str = "workspaces";
    pub(crate) const CONTAINERS: &str = "boards";
    pub(crate) const WIKIS: &str = "wikis";
    pub(crate) const DIARIES: &str = "diaries";
    pub(crate) const JOURNALS: &str = "journals";
    pub(crate) const COURSES: &str = "courses";
    pub(crate) const TRIPS: &str = "trips";
    pub(crate) const GOALS: &str = "goals";
    pub(crate) const READER: &str = "reader";
    pub(crate) const MEMBERS: &str = "members";
    pub(crate) const PUBLIC_LINKS: &str = "public-links";
    pub(crate) const FORMS: &str = "forms";
    pub(crate) const AUTOMATIONS: &str = "automations";
    pub(crate) const CARDS: &str = "cards";
    pub(crate) const REFERENCES: &str = "references";
    pub(crate) const SYNCED_BLOCKS: &str = "synced-blocks";
    pub(crate) const SIDEBAR: &str = "sidebar";
    pub(crate) const FILES: &str = "files";
    pub(crate) const LIBRARY: &str = "library";
    pub(crate) const ARCHIVES: &str = "archives";
    pub(crate) const SUBSCRIPTIONS: &str = "subscriptions";
    pub(crate) const NOTIFICATIONS: &str = "notifications";
    pub(crate) const TIME: &str = "time";
    pub(crate) const ORGANIZATION: &str = "organization";
    pub(crate) const WEBHOOKS: &str = "webhooks";
    pub(crate) const API_TOKENS: &str = "api-tokens";
    pub(crate) const MCP: &str = "mcp";
    pub(crate) const AI: &str = "ai";
    pub(crate) const OPERATOR: &str = "operator";
    pub(crate) const CATALOGS: &str = "catalogs";
}

/// The tags in the order the document lists them, each with what it is about.
pub(super) const TAGS: [(&str, &str); 33] = [
    (
        tag::SYSTEM,
        "Whether the server is there, and what a client must know before it signs in.",
    ),
    (
        tag::AUTH,
        "Signing in and out, registering, and changing the password.",
    ),
    (
        tag::USERS,
        "The user of the session, their settings, and other users.",
    ),
    (
        tag::WORKSPACES,
        "The workspaces a user is a member of, what is in a workspace, and its users.",
    ),
    (tag::CONTAINERS, "Boards and templates."),
    (
        tag::WIKIS,
        "Wikis and their pages. A wiki is a board of the kind `wiki`: who is on it, its \
         sharing, its files, its place in the sidebar and in the trash are asked as a \
         board's are, under `/containers/{containerId}` with the wiki's identifier.",
    ),
    (
        tag::DIARIES,
        "Diaries and their entries, in the workspace of a user's own space and nowhere \
         else. A diary is a board of the kind `diary` that holds one entry a day and \
         nothing else; its owner alone reads it. What it shares with a board is asked \
         under `/containers/{containerId}` with the diary's identifier: the diary itself \
         (`getContainer`), its title, description and icon (`patchContainer`), the trash \
         (`deleteContainer`, `restoreContainer`, `getDeletedContainers`), its files and \
         their versions and leases, its place in the sidebar, and its archive \
         (`exportContainer`; the archive of the workspace holds its diaries, and an \
         archive that is imported makes each diary anew, in the user's own space only). \
         Its entries are found by `searchWorkspaceContent`, by their writer. What is about \
         the people of a board answers 404 for a diary, as for an identifier of nothing: \
         its members, joining and leaving it, its groups, its link (`/public-link`, \
         `/shared/{containerId}`), invitations to it, and `duplicateContainer`. So do the \
         operations under `/boards/{boardId}` and `/wikis/{wikiId}`: a diary has no \
         blocks but its entries, no cards, no views, no pages, no comments and no \
         templates; and no reference names an entry.",
    ),
    (
        tag::JOURNALS,
        "Journals and their chronological multi-entry logbook entries, available in both \
         personal and shared workspaces. A journal is a container of the kind `journal` \
         that supports multiple timestamped entries per day, tags, search, backlinks, \
         optional public links, API tokens/MCP tools, AI assist, and SHA-256 revision \
         sealing. Membership, sharing, files, sidebar placement, trash, and export work \
         under `/containers/{containerId}` with the journal's identifier.",
    ),
    (
        tag::COURSES,
        "Courses and their chapters and units. A course is a container of the kind \
         `course`: who is on it, its groups, invitations, public link, files, place in \
         the sidebar and trash, and export and import work under \
         `/containers/{containerId}` with the course's identifier. Open courses are read \
         and searched without joining, as open wikis are.",
    ),
    (
        tag::TRIPS,
        "Dedicated 4-tab Trip containers (`kind: \"trip\"`): itinerary stops & Plan B \
         wishlist, bookings, multi-currency expenses & settlement, preparation/packing/contacts, \
         server-proxied Google Maps Platform endpoints, offline GPX/GeoJSON/ICS exports, and \
         `.xlsx` workbook import.",
    ),
    (
        tag::GOALS,
        "The objectives of a workspace (OKR): key results counted by hand or read live \
         from a board's cards or the owner's time, only where the caller reads the source, \
         aligned two levels deep, and weekly traffic-light check-ins.",
    ),
    (
        tag::READER,
        "The reader of a workspace: the pages its members clip, kept as Markdown to read \
         offline, the RSS and Atom feeds they subscribe to, and the passages they mark, \
         each of which makes its author an FSRS card. The server fetches what is named \
         from public `https` addresses alone, each redirect checked again. A user's own \
         space has no reader, and a guest none either.",
    ),
    (tag::MEMBERS, "Who is on a board, and with which role."),
    (
        tag::PUBLIC_LINKS,
        "Sharing a board with whoever has its public link.",
    ),
    (
        tag::FORMS,
        "The intake forms of a board: its admins make them, and whoever holds a form's \
         address sends the board a card through it, without an account.",
    ),
    (
        tag::AUTOMATIONS,
        "The automations of a board: rules its admins set, \"when this happens to a card, \
         if the card is so, then do this\", which run on every write of a card of the \
         board, in the write's transaction, with the rights of the admin who last saved \
         them.",
    ),
    (tag::CARDS, "The blocks of type `card`, as cards."),
    (
        tag::REFERENCES,
        "What the bodies of a workspace name: a body holds the identifier of a card, a \
         page or a unit (the node `reference`), and what that is called is told here, to \
         each user what they read.",
    ),
    (
        tag::SYNCED_BLOCKS,
        "Bi-directional synced blocks shared across wiki pages, board cards, and course \
         units within one workspace (never diaries). Governed by the view and edit \
         permissions of `sourceContainerId` with optimistic concurrency and live \
         WebSocket refresh.",
    ),
    (
        tag::SIDEBAR,
        "A user's categories and the boards filed under them.",
    ),
    (tag::FILES, "The files of a board."),
    (
        tag::LIBRARY,
        "Private-by-default paper library, page-level Korean/multilingual search, DOI/arXiv \
         ingestion, bibliography import, and card/wiki citations with permission-filtered Lab \
         Citation Backlinks.",
    ),
    (tag::ARCHIVES, "Exporting boards and importing them."),
    (tag::SUBSCRIPTIONS, "Subscriptions to blocks."),
    (
        tag::NOTIFICATIONS,
        "What the user was told inside the application: mentions and cards given to them.",
    ),
    (
        tag::TIME,
        "Personal time tracking entries and the single active timer of the user of the \
         session. Every entry is private to its owner across all organizations.",
    ),
    (
        tag::ORGANIZATION,
        "What an organization's administrators manage: the organization, its members' \
         roles, its workspaces and their trash, joining a workspace, and the audit logs.",
    ),
    (
        tag::WEBHOOKS,
        "The webhooks of an organization, for its administrators: the endpoints the server \
         posts its events to, signed (`fvoci-signature: t=<unix seconds>,v1=<hex>`, the \
         HMAC-SHA256 under the endpoint's secret of `t`, a dot, and the body) and named \
         (`fvoci-event-id`, the same every time the event is posted), and the log of what \
         was posted. The body of a post is a `WebhookEvent`, which names what happened by \
         identifiers alone. An account's own space has no webhooks.",
    ),
    (
        tag::API_TOKENS,
        "Personal API tokens: what a user gives an agent to read, or read and write, the \
         content of some of their workspaces on their behalf (see \"Personal API tokens\" \
         above).",
    ),
    (
        tag::MCP,
        "The Model Context Protocol server, by which an agent with a personal API token \
         reads and writes what the token reaches, through 66 tools: 45 read and 21 write. \
         They cover the workspaces, their search, activity, calendar and graph of links; \
         boards with their cards, comments, files, automations, views, forms and numbers; \
         wikis with their pages and versions; journals; courses with their units, reviews and \
         review cards; trips; routines; goals; the reader; catalogs; the paper library; \
         booking links and what was booked through them; and time entries with their sums. \
         No tool reaches a diary.",
    ),
    (
        tag::CATALOGS,
        "Taste and place catalogs: the collections of a workspace where its members record \
         what they ate, drank, read, watched and visited, each entry with a rating in half \
         stars, a one-line review, tags, a cover photo and a place on the map read offline \
         from a pasted map link. A guest of the workspace is not answered. Nothing of a \
         catalog is sent to an outside service: no webhook, no AI, no map service.",
    ),
    (
        tag::AI,
        "The AI assistant: an organization's settings of it, for its administrators, and \
         the suggestions it makes about a card or a wiki page its members read. Nothing is \
         sent to the provider until an administrator turns it on, and nothing of a diary \
         ever is.",
    ),
    (
        tag::OPERATOR,
        "SaaS operator compliance endpoints for instance administrators with recent \
         password confirmation (`confirmPassword`). Handles account/organization metadata \
         and immutable Korean PIPA legal registers only; never exposes customer content, \
         personal spaces, or diaries.",
    ),
];

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::{TAGS, tag};
    use crate::api::contract::DESCRIPTION;

    /// What `tools/list` answers a token that writes, which a test of the MCP server holds
    /// to the tools there are.
    const LISTED: &str = include_str!("../mcp/tools.json");

    #[derive(Deserialize)]
    struct Listing {
        tools: Vec<ListedTool>,
    }

    #[derive(Deserialize)]
    struct ListedTool {
        annotations: Annotations,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Annotations {
        read_only_hint: bool,
    }

    /// A tool that is added or taken away changes the numbers people are told.
    #[test]
    fn the_contract_counts_the_tools_there_are() {
        let listing: Listing = serde_json::from_str(LISTED).expect("the listing of the tools");
        let all = listing.tools.len();
        let read = listing
            .tools
            .iter()
            .filter(|tool| tool.annotations.read_only_hint)
            .count();
        let write = all - read;
        let (_, about) = TAGS
            .into_iter()
            .find(|(name, _)| *name == tag::MCP)
            .expect("the tag of the MCP server");
        let counted = format!("{all} tools: {read} read and {write} write");
        assert!(about.contains(&counted), "{counted:?} in {about}");
        let counted = format!("{all} tools ({read} read, {write} write");
        assert!(DESCRIPTION.contains(&counted), "{counted:?} in the head");
    }
}
