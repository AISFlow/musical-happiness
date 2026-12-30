//! The records of several files of a board, read together.

use fvoci_model::FileRecord;

use super::{FILE_COLUMNS, NAME_LOOKUP_CHUNK};
use crate::Store;
use crate::db::{Id, Param};
use crate::error::StoreError;

impl Store {
    /// Returns the records of the files a board has under `stored_names`, in no order,
    /// in one query for every five hundred of them: none for a name the board
    /// has no file of. A file of another board is not found.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn get_file_records(
        &self,
        container_id: &str,
        stored_names: &[&str],
    ) -> Result<Vec<FileRecord>, StoreError> {
        self.with_conn(async |scope| {
            let mut records: Vec<FileRecord> = Vec::with_capacity(stored_names.len());
            for chunk in stored_names.chunks(NAME_LOOKUP_CHUNK) {
                let names = chunk.iter().map(|name| (*name).to_owned()).collect();
                let mut sql =
                    scope.sql(["SELECT ", FILE_COLUMNS, " FROM files WHERE container_id = "]);
                sql.bind(Id(container_id))
                    .push_bind(" AND name = ANY(", Param::OptTexts(Some(names)))
                    .push("::text[])");
                let found: Vec<FileRecord> = scope.all(sql).await?;
                records.extend(found);
            }
            Ok(records)
        })
        .await
    }
}
