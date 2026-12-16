//! Patching a block whose current stored state and container workspace are already loaded.

use fvoci_model::{Block, BlockPatch};
use fvoci_store::ByAgent;

use super::{
    App, ChangeAction, ChangeNotification, Changes, besides, cards_made_after, log_notification,
};
use crate::collab::OverEditors;
use crate::error::AppError;

impl App {
    /// Applies `patch` to `old_block` (known to live in `workspace_id`) without re-reading
    /// the block or its container before acquiring the collaborative room / structure lock.
    ///
    /// Preserves all collaborative write coordination (`OverEditors`, `read_past_body_writes`),
    /// optimistic concurrency checks in [`fvoci_store::Store::patch_block_renumbering`],
    /// and websocket/webhook notifications.
    ///
    /// # Errors
    ///
    /// As [`App::patch_block_as`].
    pub(in crate::app) async fn patch_loaded_block_as(
        &self,
        old_block: Block,
        workspace_id: &str,
        patch: &BlockPatch,
        modified_by: &str,
        notification: ChangeNotification,
        agent: Option<ByAgent<'_>>,
    ) -> Result<Block, AppError> {
        let block_id = old_block.id.clone();
        // A whole body is written around the document of a body edited together: one
        // the patch sets, and one a completion that advances the card in place unchecks.
        let whole_body_cards = if crate::collab::writes_body_whole(&old_block, patch) {
            vec![(block_id.clone(), old_block.container_id.clone())]
        } else {
            Vec::new()
        };
        // An agent that sets no body writes nothing over what people type: they are
        // sent the body the server unchecked, after what they typed was written to it.
        let over = match agent {
            Some(_) if !patch.body.is_keep() => OverEditors::Refuse,
            _ => OverEditors::Replace,
        };
        let read = (!whole_body_cards.is_empty()).then(|| old_block.clone());
        let agent = agent.map(|agent| {
            (
                agent.token_id.to_owned(),
                agent.token_name.to_owned(),
                agent.notify_self,
            )
        });
        let (patch, modified_by) = (patch.clone(), modified_by.to_owned());
        let write = async move |app: Self| {
            let agent = agent
                .as_ref()
                .map(|(token_id, token_name, notify_self)| ByAgent {
                    token_id,
                    token_name,
                    notify_self: *notify_self,
                });
            let patch = match read {
                Some(read) => app.read_past_body_writes(&read, patch).await?,
                None => patch,
            };
            Ok(app
                .store_telling(notification)
                .patch_block_renumbering(&block_id, &patch, &modified_by, agent)
                .await?)
        };
        let (block, renumbered) = if whole_body_cards.is_empty() {
            self.write_blocks(
                vec![old_block.container_id.clone()],
                whole_body_cards,
                write,
            )
            .await?
        } else {
            self.collab()
                .write_whole_over(self, whole_body_cards, over, write)
                .await?
        };
        log_notification(notification, ChangeAction::Update, &block.id);
        // The next card completing it made, told after it.
        let made = cards_made_after(
            std::slice::from_ref(&old_block),
            std::slice::from_ref(&block),
        );
        let renumbered = besides(renumbered, &made);
        self.tell(
            Changes::in_workspace(workspace_id)
                .changed([block.clone()])
                .reread(made)
                .changed(renumbered),
        );
        Ok(block)
    }
}
