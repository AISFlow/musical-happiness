//! What the head of the contract says about the API as a whole.

/// What the head of the document says about the API as a whole.
pub(super) const DESCRIPTION: &str = "\
The API of an FVOCI server.

## Signing in

`login` answers with a `Set-Cookie` header that carries the session: the cookie \
`__Host-fvoci_session` where the server is reached over HTTPS, `fvoci_session` over plain \
HTTP. It is `HttpOnly`, so a page's scripts never see it, and a browser sends it by itself. \
A client that is no browser may send the cookie's value as `Authorization: Bearer <value>` \
instead. The operations under `/shared/{containerId}` need no session: they read a shared board with its \
`readToken`, and look at no session that comes along.

## Personal API tokens

A user makes a personal API token (`createApiToken`) for an agent, which sends it as \
`Authorization: Bearer fvoci_pat_...`, never in a cookie. A token reaches the workspaces it \
names, of those its owner works in (no guest's), and the owner's own space if it was given \
that, but never a diary. It reads (`scope` `read`), or reads and writes the content of cards, \
pages, units, their comments and files (`write`): an operation says in its description \
whether a token is taken, and which. Every other operation answers a token with 403 and the \
reason `token_forbidden_endpoint`, the websocket too: what is of the account, of who is \
on what, of what is shared, and of an administrator is done by a person. A token that reads \
only is answered 403 with the reason `token_scope_insufficient` where an operation writes. A \
token sends at most 120 requests a minute, and the tokens that reach one organization 600 \
together; past that it is answered 429 with `Retry-After` and the reason `token_rate_limited`. \
It lasts as long as it was made for (90 days unless asked, at most 365, at most 90 where it \
reaches an organization that takes only sessions made through its provider), and ends with \
what ends its owner's sessions: a password changed, set or reset, the identity it was made \
through unlinked, the provider it was made through changed or removed, the account put out \
of use. An organization that takes only sessions made through its provider holds to its 90 \
days a token made before it did: older, the token is answered 401 there with the reason \
`token_expired_for_organization`.

An agent may instead speak the Model Context Protocol to `POST /api/v1/mcp` (`postMcp`), \
which takes a token and nothing else. Its 66 tools (45 read, 21 write; the tag `mcp` says of \
what) serve the token with the limits and refusals of the operations above, and a token that \
reads only is told of no tool that writes.

## Requests that change something

Every request whose method is not `GET`, `HEAD` or `OPTIONS` needs the header \
`X-Requested-With: XMLHttpRequest`, unless it has a bearer token, and is refused with 403 \
and the reason `csrf` without it. If it has an `Origin` header, the origin must be the \
server's own (or one the server was configured to accept); otherwise it is refused with 403 \
and the reason `foreign_origin`.

A page should make these requests with `fetch` in its default mode, `cors`. The server sends \
its pages with `Referrer-Policy: no-referrer`, and under that policy a browser writes \
`Origin: null` on a changing request of any other mode (`same-origin`, `no-cors`, or a form \
the browser posts itself), which is refused as a foreign origin.

## Answers

An operation answers 200 with a body, 201 with what it made, or 204 with no body. Every \
other status comes with a `Problem`, the problem details of RFC 9457, as \
`application/problem+json`: `type` names the kind of the problem and is the same for every \
problem of the kind, `title` is its name, `status` repeats the status and `detail` says what \
went wrong this time. `type` is `/problems/<name>` under the path the server is served at, \
the address of a page of text about the kind; `/problems` lists them, and so does \
`x-problem-types` of the schema `Problem`, as they are on a server at the root of its host \
(a server under a path has that path before each). `reason` tells apart causes a client must tell apart; a \
problem with a `reason` has the `type` of that name, written with hyphens, and any other the \
`type` of its status. `errors` lists what of the request was refused, each by a JSON Pointer \
into the body (`pointer`), the name of a parameter of the query or the path (`parameter`), or \
the name of a header (`header`). `limit` is the limit that was exceeded: bytes for a body \
that was too large (413), a count for too many of something. `instance` is the request, `urn:uuid:` and its `requestId`. A session that \
is missing or over is 401. What the user may not see is 404, as if it were not there; what \
they may see but not do is 403. A path that is no operation is 404 too, and a method an \
operation's path does not have is 405.

A request without a session whose JSON body has more than 64 KiB is 413 before it is 401. \
A body larger than its route reads is 413 with the reason `request_too_large` and the `limit` \
in bytes. A JSON body is read past 64 KiB while its account (by a session or a token) sends no more than two such at once, and the server reads no more than eight (unless configured otherwise): one more is 429 with the reason `large_bodies_busy` and a `Retry-After` of about as long as a permit is held: as long as the youngest permit in the way has been so far, or as permits were held lately, 1 to 60 seconds. A JSON body must keep coming until it has come whole, or it is 408 with the reason `request_too_slow`: it may pause for no more than 5 seconds, must pass 64 KiB within 11 seconds, and once past 64 KiB must send 64 KiB more for each second after the first. Its account's grace gives one of its bodies at a time 10 seconds more, while no more than half the server's permits have one; an account whose body needed the grace, falling behind that first second, has none for 60 seconds after that body ends. A 429 or a 408 is sent as soon as it is decided, while the body may still be coming, and on HTTP/1.1 the connection closes after it; what the client sends meanwhile is read and thrown away for up to 5 seconds. Either way nothing was done. A write a page sends again after such a refusal names, in `X-Fvoci-Account`, the user it was first sent as: under a session of another user it is 412 with the reason `another_account`, and nothing was done. An import the server has no room for at once is 429 with `Retry-After` and the reason `server_imports_busy` (one of the user's own still running is `import_running`): nothing was done, an upload it names stays to be named again, and the same request may be sent again after the wait.

Any request may be answered 503 with the reason `database_busy`: the database did not take \
one of its statements in time (another write held the file, or no connection to it was to be \
had). That statement did nothing and may be taken a moment later. A request of one step may \
be sent again as it is; of one of several (`tusPatch`, `importArchive`) what was done \
before stays done, and sent again it is answered as its operation says.

The identifiers of users, workspaces, boards, blocks and categories are UUIDs, written \
lower-case with hyphens; a client takes every identifier as an opaque string. A `fileId` is \
no UUID: it is an unguessable name that ends in the file's extension. Times are \
milliseconds since the Unix epoch.

## Lists

Every list comes in an order, and the description of each operation says which. Where it \
says nothing else, the order is that of creation, oldest first, and by identifier among \
what was created in the same millisecond.

## Cards of a board

A board has at most 10000 cards that are no templates, sub-cards among them; those in the \
trash are not counted. Every write that would add one more (`createCard`, a template made a \
card, `duplicateCard`, the next card of a completed card that repeats, \
`batchRestoreCards`, `importArchive`) is refused with 400, the reason `too_many_cards` and \
the `limit`; a template is not counted. The board's manual order is the cards' own: each \
card has its place (`order`), which the server gives it (last, for a new card), and which \
only `moveViewCards`, `duplicateCard` and `revertCards` change. Cards are listed in it by \
`order` and identifier, and those without one after them, oldest first.

## The user's own space

Every account has a space of its own from the moment it is made, however it was made: \
an organization of the `kind` `personal` with the account as its only member and one \
workspace, which `getMyWorkspaces` lists with that `kind`. Its workspace is a workspace \
like another to the operations under `/w/{workspaceId}`: boards, wikis, files, search, \
the trash, export and import, and sharing by a public link (`setPublicLink`) work in it as \
anywhere. It has no name (a client calls it by the reader's language) and takes none.

What it has not is other people, and anybody to administer it. Its identifier is 404 \
for every operation under `/org/{orgId}` (the organization and its settings, its \
members, its workspaces, joining one as an administrator, its audit log, its provider \
of sign-ins), for its owner as for anybody else, and no answer of those operations \
names it. Under its workspace these are 404, as for a workspace that is not there: \
`createInvitation`, `getInvitations`, `revokeInvitation`, `emailInvitation`, \
`setGuestInvitations`, `setWorkspaceRole`, `removeWorkspaceMember`, the operations on teams (`/w/{workspaceId}/teams` and what is \
under it) and on the teams of a board or a wiki \
(`/w/{workspaceId}/containers/{containerId}/teams`). It has no login page \
(`getLoginOptions`) and no sign-in through a provider starts for it. Nothing in it is \
moved to or from another organization but by export and import, and no reference \
reaches into it from outside or out of it. What changes in it is told to nobody else: \
it has no webhook endpoint (`createWebhook` is 404 for it, as `OrgAdmin` is), and it is \
in no audit log anybody but its owner reads.

An account that was made by a sign-in through an organization's provider has no \
password (`hasPassword` of `getMe`), and until it has one its space is reached by any \
session of the account. It is given one by `setPassword`, so that its person reaches \
the space when they are no longer in that organization. Once the account has a \
password, the space takes only sessions that have shown it: one made with it (`login`), \
and one made through a provider that gave it since (`confirmPassword`). A provider is \
an organization's, and whoever holds it could make a session of the account. To a \
session made through a provider that has not given the password, the routes under the \
space's `/w/{workspaceId}` then answer 401 with the reason \
`password_sign_in_required`, `getMyWorkspaces` lists the space with `passwordRequired` \
true, `getAccountDeletion` names it without \
what is in it, and the websocket follows nothing of it for such a session \
(`contracts/websocket.md`). The session stays and opens what it opened of the \
organizations.

There are two ways in from there. `confirmPassword` keeps the session: it gives the \
password once, and from then until it ends the session opens the space beside what it \
opened before, so that somebody whose organization takes only sessions made through \
its provider (`sso_required`) goes between that organization and the space without \
signing in again. Signing in with the password (`login`) opens the space too, in a new \
session, which such an organization then asks to sign in through its provider again. \
What a session confirmed opens the account's own space and nothing else: not what is \
another account's, and nothing of an organization that takes only sessions made \
through a provider other than the session's own. It goes with the session: a change \
of the password (`changePassword`, a reset, the operator's) ends the account's other \
sessions, as it always did, and what they confirmed with them. What is shared from \
the space by a public link is read without a session, and is not closed so.

It goes with its account: `getAccountDeletion` names it among `organizations` always, \
and while the account waits to be deleted it is closed with the account: what is \
shared from it by a public link answers 404 as a link that is not there, and answers \
again if the deletion is cancelled.

## Bodies edited together

While people edit a card's body together the server holds it as a Y document. What it \
refuses of an editor has the reason `update_refused`, `update_out_of_step`, \
`update_too_large`, `document_too_large` or `table_too_large` (`table_too_large` also \
comes from writing a body whole over HTTP when a table has more than 200 rows or more \
than 20 columns); `too_many_documents` and \
`document_unavailable` say that it cannot take the document for now. A write of a card's \
whole body here (a patch of the card or of blocks, a card stored again) first writes to the \
card what its editors typed: a `readAt` from before that is refused with 409, and if it \
cannot be written the write is refused with `document_unavailable`. The editors \
themselves speak to the server over the websocket, whose messages name the same reasons \
(`contracts/websocket.md`); `document_read_only`, `connection_too_slow`, \
`too_many_documents_joined`, `document_full`, `too_many_connections_joined` and \
`too_many_frames` come only there. The \
page of each kind says when it comes.

## Request bodies

A request schema lists the members a request is for. A member that is not required may be \
left out. `null` is a value only of a member whose schema allows it, and is then none; `null` \
for any other member is refused with 400, as a value of another type is. A member the schema \
marks as required is one the request cannot do without; \
where the server takes a missing one as empty instead of refusing the request, the result \
is that of the empty value (a login without a password is a failed login). A body with \
members the schema does not list is mostly not refused for them. The exceptions: \
`patchUserSettings`, `patchMe` and `createSubscription` refuse every member they do not know, `createBoard` and \
`createCategory` refuse an `id`, and `setPublicLink` refuses a `token`.";
