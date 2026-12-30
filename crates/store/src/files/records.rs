//! The files of a container under several stored names, listed together.

use std::collections::HashSet;

use fvoci_model::ListedFile;

use super::NAME_LOOKUP_CHUNK;
use crate::Store;
use crate::db::{Id, Param};
use crate::error::StoreError;

impl Store {
    /// Lists the files a container has under `stored_names`, in no order and each once
    /// however often it is named, in one query for every five hundred names: none for
    /// a name the container has no file of. A file of another container is not found.
    ///
    /// Only what a list shows of a file is read. The text kept of it for the search,
    /// which may be large, is not.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn files_named(
        &self,
        container_id: &str,
        stored_names: &[&str],
    ) -> Result<Vec<ListedFile>, StoreError> {
        let mut seen = HashSet::with_capacity(stored_names.len());
        let once: Vec<&str> = stored_names
            .iter()
            .copied()
            .filter(|name| seen.insert(*name))
            .collect();
        self.with_conn(async |scope| {
            let mut files: Vec<ListedFile> = Vec::with_capacity(once.len());
            for chunk in once.chunks(NAME_LOOKUP_CHUNK) {
                let names = chunk.iter().map(|name| (*name).to_owned()).collect();
                let mut sql = scope.sql(
                    "SELECT name, original_name, extension, size, created_at \
                     FROM files WHERE container_id = ",
                );
                sql.bind(Id(container_id))
                    .push_bind(" AND name = ANY(", Param::OptTexts(Some(names)))
                    .push("::text[])");
                for row in scope.fetch_all(sql).await? {
                    files.push(ListedFile {
                        file_id: row.text(0)?,
                        name: row.text(1)?,
                        extension: row.text(2)?,
                        size: row.int(3)?,
                        created_at: row.time(4)?,
                    });
                }
            }
            Ok(files)
        })
        .await
    }
}
