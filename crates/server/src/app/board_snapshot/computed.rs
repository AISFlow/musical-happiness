//! The values the server computes for a board's cards: its formulas and rollups
//! ([`App::board_computed`]; [`App::computed_of_cards`] of cards read already), and what
//! a formula would come to before it is stored ([`App::formula_preview`]).

use fvoci_model::Container;
use fvoci_model::computed::{
    BoardComputed, BoardSource, CardSource, FormulaPreview, FormulaPreviewRequest, zone_of,
};
use fvoci_model::formula::Clock;

use super::super::{App, Device};
use crate::auth::now_millis;
use crate::error::AppError;

impl App {
    /// The formulas and rollups of the board `board_id` for each of its cards, as
    /// `user_id` reads them: dates count in their time zone (that of their settings, or
    /// of `device` where those leave it to the device), and a rollup of time counts what
    /// they logged alone. The caller has checked that they may read the board.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the board cannot be read, and a server error for a
    /// board whose computed properties are refused, which no stored board is.
    pub async fn board_computed(
        &self,
        user_id: &str,
        board_id: &str,
        device: &Device,
    ) -> Result<BoardComputed, AppError> {
        let zone = zone_of(&self.user_time_zone(user_id, device).await?);
        let source = self
            .store()
            .board_computed_source(board_id, user_id)
            .await?;
        source
            .evaluate(Clock {
                now: now_millis(),
                zone: &zone,
            })
            .map_err(AppError::internal)
    }

    /// The formulas and rollups of `cards`, the cards of `board` (templates aside) read
    /// already, as [`App::board_computed`] computes them for `user_id`: an export's
    /// computed cells are of the very cards it exports, not of a second reading the
    /// board may have changed in between. Nothing for a board that computes nothing.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the reader's logged time cannot be read, and a server
    /// error for a board whose computed properties are refused, which no stored board is.
    pub(crate) async fn computed_of_cards(
        &self,
        user_id: &str,
        board: &Container,
        cards: Vec<CardSource>,
        device: &Device,
    ) -> Result<BoardComputed, AppError> {
        if !board
            .card_properties
            .iter()
            .any(|definition| definition.property_type.is_computed())
        {
            return Ok(BoardComputed::default());
        }
        let zone = zone_of(&self.user_time_zone(user_id, device).await?);
        let source = BoardSource {
            definitions: board.card_properties.clone(),
            done_when: board.done_when.clone(),
            cards,
            logged: self.store().board_logged_time(&board.id, user_id).await?,
        };
        source
            .evaluate(Clock {
                now: now_millis(),
                zone: &zone,
            })
            .map_err(AppError::internal)
    }

    /// What `request`'s formula would come to on the board `board_id`, read as
    /// [`App::board_computed`] reads it (though the board computes nothing yet): its type
    /// and its values on the board's oldest cards, or what is wrong with it. The caller
    /// has checked that they may read the board.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the board cannot be read.
    pub async fn formula_preview(
        &self,
        user_id: &str,
        board_id: &str,
        device: &Device,
        request: &FormulaPreviewRequest,
    ) -> Result<FormulaPreview, AppError> {
        let zone = zone_of(&self.user_time_zone(user_id, device).await?);
        let source = self.store().board_preview_source(board_id, user_id).await?;
        Ok(source.preview(
            request,
            Clock {
                now: now_millis(),
                zone: &zone,
            },
        ))
    }
}
