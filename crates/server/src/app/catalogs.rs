//! The taste and place catalogs of a workspace, as the routes ask for them: each call
//! is the store's, with the error said of the catalog or the entry it is about, and a
//! cover photo committed with the blob that holds it.
//!
//! Who may ask is the routes' to decide (members who work in the workspace); the store
//! keeps the workspace's catalogs to the workspace and the organization's wall.

use fvoci_model::catalog::{
    Catalog, CatalogCategory, CatalogChange, CatalogCoverTarget, CatalogEntry, CatalogEntryChange,
    CatalogEntryDraft, CatalogEntryFilter, CatalogEntryPage, CatalogRecap, CoverImageType,
    NewCatalog,
};
use fvoci_store::BlobAttach;

use super::{App, StreamingBlobSink};
use crate::error::AppError;

/// What a missing catalog is called in an error.
const CATALOG: &str = "catalog";
/// What a missing entry is called in an error.
const ENTRY: &str = "catalog entry";

/// A cover as it is stored: where its bytes are, how many, and its format.
#[derive(Debug)]
pub struct StoredCover {
    /// The path of the blob in the organization's storage.
    pub path: String,
    /// Its length in bytes.
    pub size: u64,
    /// Its format.
    pub kind: CoverImageType,
}

impl App {
    /// The catalogs of `workspace_id`, in their order.
    ///
    /// # Errors
    ///
    /// The store's.
    pub async fn list_catalogs(&self, workspace_id: &str) -> Result<Vec<Catalog>, AppError> {
        Ok(self.store().list_catalogs(workspace_id).await?)
    }

    /// Makes a catalog in `workspace_id`, last in its order.
    ///
    /// # Errors
    ///
    /// 400 for a workspace that has as many catalogs as it may.
    pub async fn create_catalog(
        &self,
        workspace_id: &str,
        user_id: &str,
        new: &NewCatalog,
        now: i64,
    ) -> Result<Catalog, AppError> {
        Ok(self
            .store()
            .create_catalog(workspace_id, user_id, new, now)
            .await?)
    }

    /// Changes the catalog `catalog_id`.
    ///
    /// # Errors
    ///
    /// 404 for a catalog the workspace does not have.
    pub async fn update_catalog(
        &self,
        workspace_id: &str,
        catalog_id: &str,
        user_id: &str,
        change: &CatalogChange,
        now: i64,
    ) -> Result<Catalog, AppError> {
        self.store()
            .update_catalog(workspace_id, catalog_id, user_id, change, now)
            .await
            .map_err(|error| AppError::from(error).context(CATALOG))
    }

    /// Deletes the catalog `catalog_id` with its entries, giving their covers back.
    ///
    /// # Errors
    ///
    /// 404 for a catalog the workspace does not have.
    pub async fn delete_catalog(
        &self,
        workspace_id: &str,
        catalog_id: &str,
        user_id: &str,
    ) -> Result<(), AppError> {
        self.store()
            .delete_catalog(workspace_id, catalog_id, user_id)
            .await
            .map_err(|error| AppError::from(error).context(CATALOG))
    }

    /// The recap of `year` (or of every year) of one catalog, or of them all.
    ///
    /// # Errors
    ///
    /// 404 for a catalog the workspace does not have.
    pub async fn catalog_recap(
        &self,
        workspace_id: &str,
        catalog_id: Option<&str>,
        year: Option<i32>,
    ) -> Result<CatalogRecap, AppError> {
        self.store()
            .catalog_recap(workspace_id, catalog_id, year)
            .await
            .map_err(|error| AppError::from(error).context(CATALOG))
    }

    /// A page of the entries of `workspace_id` that `filter` asks for.
    ///
    /// # Errors
    ///
    /// The store's.
    pub async fn catalog_entries(
        &self,
        workspace_id: &str,
        filter: &CatalogEntryFilter,
    ) -> Result<CatalogEntryPage, AppError> {
        Ok(self.store().catalog_entries(workspace_id, filter).await?)
    }

    /// As [`App::catalog_entries`], of the catalogs of `category` alone if it names one.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub(crate) async fn catalog_entries_of(
        &self,
        workspace_id: &str,
        category: Option<CatalogCategory>,
        filter: &CatalogEntryFilter,
    ) -> Result<CatalogEntryPage, AppError> {
        Ok(self
            .store()
            .catalog_entries_of(workspace_id, category, filter)
            .await?)
    }

    /// The entry `entry_id` of the catalog `catalog_id`.
    ///
    /// # Errors
    ///
    /// 404 for an entry the catalog does not have.
    pub async fn catalog_entry(
        &self,
        workspace_id: &str,
        catalog_id: &str,
        entry_id: &str,
    ) -> Result<CatalogEntry, AppError> {
        self.store()
            .catalog_entry(workspace_id, catalog_id, entry_id)
            .await
            .map_err(|error| AppError::from(error).context(ENTRY))
    }

    /// Records an entry in the catalog `catalog_id`.
    ///
    /// # Errors
    ///
    /// 404 for a catalog the workspace does not have; 400 for one that is full.
    pub async fn create_catalog_entry(
        &self,
        workspace_id: &str,
        catalog_id: &str,
        user_id: &str,
        draft: &CatalogEntryDraft,
        now: i64,
    ) -> Result<CatalogEntry, AppError> {
        self.store()
            .create_catalog_entry(workspace_id, catalog_id, user_id, draft, now)
            .await
            .map_err(|error| AppError::from(error).context(CATALOG))
    }

    /// As [`App::create_catalog_entry`], in a catalog that is of the category named, if
    /// one is.
    ///
    /// # Errors
    ///
    /// As [`App::create_catalog_entry`]; 400 also for a catalog of another category.
    pub(crate) async fn create_catalog_entry_in(
        &self,
        place: (&str, &str, Option<CatalogCategory>),
        user_id: &str,
        draft: &CatalogEntryDraft,
        now: i64,
    ) -> Result<CatalogEntry, AppError> {
        self.store()
            .create_catalog_entry_in(place, user_id, draft, now)
            .await
            .map_err(|error| AppError::from(error).context(CATALOG))
    }

    /// As [`App::update_catalog_entry`], in a catalog that is of the category named, if
    /// one is.
    ///
    /// # Errors
    ///
    /// As [`App::update_catalog_entry`]; 400 also for a catalog of another category.
    pub(crate) async fn update_catalog_entry_in(
        &self,
        place: (&str, &str, Option<CatalogCategory>),
        entry_id: &str,
        user_id: &str,
        change: &CatalogEntryChange,
        now: i64,
    ) -> Result<CatalogEntry, AppError> {
        self.store()
            .update_catalog_entry_in(place, entry_id, user_id, change, now)
            .await
            .map_err(|error| AppError::from(error).context(ENTRY))
    }

    /// Changes the entry `entry_id`.
    ///
    /// # Errors
    ///
    /// 404 for an entry the catalog does not have.
    pub async fn update_catalog_entry(
        &self,
        workspace_id: &str,
        catalog_id: &str,
        entry_id: &str,
        user_id: &str,
        change: &CatalogEntryChange,
        now: i64,
    ) -> Result<CatalogEntry, AppError> {
        self.store()
            .update_catalog_entry(workspace_id, catalog_id, entry_id, user_id, change, now)
            .await
            .map_err(|error| AppError::from(error).context(ENTRY))
    }

    /// Deletes the entry `entry_id`, giving its cover back.
    ///
    /// # Errors
    ///
    /// 404 for an entry the catalog does not have.
    pub async fn delete_catalog_entry(
        &self,
        workspace_id: &str,
        catalog_id: &str,
        entry_id: &str,
        user_id: &str,
    ) -> Result<(), AppError> {
        self.store()
            .delete_catalog_entry(workspace_id, catalog_id, entry_id, user_id)
            .await
            .map_err(|error| AppError::from(error).context(ENTRY))
    }

    /// Commits the photo `sink` holds as the cover of `target`'s entry, in the
    /// transaction that commits its blob, which gives back the cover it replaces; the
    /// entry with its new cover.
    ///
    /// # Errors
    ///
    /// 404 for an entry the catalog no longer has (the blob is then not kept); 507 for
    /// an organization whose storage is full.
    pub async fn attach_catalog_cover(
        &self,
        sink: StreamingBlobSink,
        target: &CatalogCoverTarget,
    ) -> Result<CatalogEntry, AppError> {
        sink.finish_attached(BlobAttach::CatalogCover(target))
            .await
            .map_err(|error| error.context(ENTRY))?;
        self.catalog_entry(&target.workspace_id, &target.catalog_id, &target.entry_id)
            .await
    }

    /// The cover of the entry `entry_id`, if it has one.
    ///
    /// # Errors
    ///
    /// 404 for an entry the catalog does not have.
    pub async fn catalog_cover(
        &self,
        workspace_id: &str,
        catalog_id: &str,
        entry_id: &str,
    ) -> Result<Option<StoredCover>, AppError> {
        let Some((path, size, kind)) = self
            .store()
            .catalog_cover(workspace_id, catalog_id, entry_id)
            .await
            .map_err(|error| AppError::from(error).context(ENTRY))?
        else {
            return Ok(None);
        };
        let size = u64::try_from(size).map_err(|_| AppError::internal("negative cover size"))?;
        Ok(Some(StoredCover { path, size, kind }))
    }

    /// Takes the cover off the entry `entry_id` and gives it back; the entry without it.
    ///
    /// # Errors
    ///
    /// 404 for an entry the catalog does not have.
    pub async fn remove_catalog_cover(
        &self,
        workspace_id: &str,
        catalog_id: &str,
        entry_id: &str,
        user_id: &str,
    ) -> Result<CatalogEntry, AppError> {
        self.store()
            .remove_catalog_cover(workspace_id, catalog_id, entry_id, user_id)
            .await
            .map_err(|error| AppError::from(error).context(ENTRY))?;
        self.catalog_entry(workspace_id, catalog_id, entry_id).await
    }
}
