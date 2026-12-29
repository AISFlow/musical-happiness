//! The descriptions of the reasons of a body edited together, and of the rooms of the
//! websocket.

use crate::error::Reason;

/// What the reasons of a body edited together mean.
pub(super) fn describe_editing_together(reason: Reason) -> &'static str {
    match reason {
        Reason::UpdateRefused => {
            "Status 400. The document of a card's body that is edited together does not take \
             the update: it is no update, writes outside the body, or would leave a document \
             that is no body. The document is as it was."
        }
        Reason::UpdateOutOfStep => {
            "Status 409. The update builds on changes the document of the body does not \
             have: the editor that made it holds another document, or one that was made \
             again. Load the document again and make the change there."
        }
        Reason::UpdateTooLarge => {
            "Status 413. The update is larger than the server takes (setting \
             `collab_update_bytes`); `limit` is the limit in bytes. Send the change in \
             smaller updates."
        }
        Reason::DocumentTooLarge => {
            "Status 413. With the update the document of the body, or the body, would be \
             larger than it may be (setting `collab_state_bytes`, and the limit of a body), \
             or the document would take more steps to read than it may; `limit` is the \
             limit in bytes."
        }
        Reason::TableTooLarge => {
            "Status 400. A table in the body has, or with the update would have, more than \
             200 rows or more than 20 columns. Nothing was changed."
        }
        Reason::TooManyDocuments => {
            "Status 503. The server holds as many documents of bodies being edited as it \
             may (settings `collab_workers`, `collab_documents_per_worker`, \
             `collab_worker_memory_bytes`). Try again when others are closed."
        }
        Reason::DocumentUnavailable => {
            "Status 503. The document of the body cannot be worked on for now: the process \
             that holds the documents ended or did not answer in time, which drops what was \
             under way, or did so again and again with this document, which is closed for \
             a while; or a write of the card's whole body came while what its editors typed \
             could not be written to the card first, and was not done; or another process \
             wrote the stored document since this one read it (a server that lost the lock \
             of its database and has not gone down yet), and this one leaves it alone. The \
             document is as it was stored before. Try again later."
        }
        Reason::ComplexBlocksUseAppend => {
            "Status 409. A body is written whole from Markdown (`bodyMarkdown`) over one \
             with blocks its Markdown does not hold as they are (`complexBlocks` of \
             `getCard` with `format=markdown`): merged cells, cells of more than a line, \
             formulas Markdown cannot write. Nothing was changed. Add Markdown after the \
             body (`appendCardMarkdown`), or write it as JSON (`body`)."
        }
        Reason::RoomHasActiveEditors => {
            "Status 409. A personal API token writes a card's body whole while people may \
             write in it, which would lose what they typed and have not sent yet. Nothing \
             was changed. Add Markdown after the body (`appendCardMarkdown`), which keeps \
             what they type, or try again once they have left."
        }
        other => describe_rooms(other),
    }
}

/// What the reasons mean that only the rooms of the websocket give (`docRefused`,
/// `docNack`, `docLeft`).
fn describe_rooms(reason: Reason) -> &'static str {
    match reason {
        Reason::DocumentReadOnly => {
            "Over the websocket only (`docNack`). The connection is in the room of the \
             card's body to read: its user reads the card's board and may not change its \
             cards. The update went to nobody; the editor that made it holds a change the \
             document does not, and comes into the room anew to drop it."
        }
        Reason::ConnectionTooSlow => {
            "Over the websocket only (`docLeft`, `docRefused`). As many messages wait \
             for the connection as may (settings `collab_queue_messages`, and twice \
             `collab_state_bytes` in bytes), and it was put out of the room, or not let \
             in, so that the others go on. The frames that waited for it of the room \
             are dropped. Come into the room again: the whole document is sent anew."
        }
        Reason::TooManyDocumentsJoined => {
            "Over the websocket only (`docRefused`). The connection is in as many rooms \
             as one connection may be (setting `collab_documents_per_connection`). Leave \
             one, or open another connection."
        }
        Reason::DocumentFull => {
            "Over the websocket only (`docRefused`). As many connections are in the room \
             of the card's body as may be (setting `collab_connections_per_document`). \
             Try again when one has left."
        }
        Reason::TooManyConnectionsJoined => {
            "Over the websocket only (`docRefused`). As many of the user's own connections \
             are in the room of the card's body as one user's may be (setting \
             `collab_connections_per_user`): the card is open in that many tabs or \
             devices. Close one of them."
        }
        Reason::TooManyFrames => {
            "Over the websocket only (`docRefused`, `docLeft`). The connection sent the \
             rooms more than it may: as many frames a second as the setting \
             `collab_frames_per_second` says, and as many at once after a pause, a \
             `joinDoc` and a sync step 1 counting as five. A `joinDoc` past it is \
             refused; a frame past it puts the connection out of the room the frame was \
             for, since the room no longer has what the connection sent. Send less often, \
             and come in again."
        }
        other => unreachable!("{other:?} is no reason of the rooms"),
    }
}
