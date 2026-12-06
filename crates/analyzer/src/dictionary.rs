//! The Korean dictionary: the release archive of lindera's ko-dic, compiled into the
//! crate, read once into a segmenter.
//!
//! The archive (`dictionary/lindera-ko-dic-7.3.0.zip`) is the file lindera publishes
//! for its release 7.3.0, as it was published: the dictionary that lindera's
//! `lindera-ko-dic` crate builds from the source of mecab-ko-dic 2.1.1-20180720,
//! downloaded at build time. Here nothing is downloaded: the archive is in the
//! repository, its SHA-256 is the one `lindera-ko-dic` 7.3.0 names in its
//! `prebuilt.json`, and a test holds it to that.
//!
//! The data is mecab-ko-dic's, under the Apache License 2.0
//! (`dictionary/NOTICE.txt`, which the archive carries too).

use std::io::{Cursor, Read as _};
use std::sync::{Arc, LazyLock};

use lindera::dictionary::Dictionary;
use lindera::dictionary::core::character_definition::CharacterDefinition;
use lindera::dictionary::core::connection_cost_matrix::ConnectionCostMatrix;
use lindera::dictionary::core::metadata::Metadata;
use lindera::dictionary::core::prefix_dictionary::PrefixDictionary;
use lindera::dictionary::core::unknown_dictionary::UnknownDictionary;
use lindera::mode::Mode;
use lindera::segmenter::Segmenter;
use zip::ZipArchive;
use zip::result::ZipError;

/// The archive, as lindera published it.
pub(crate) const ARCHIVE: &[u8] = include_bytes!("../dictionary/lindera-ko-dic-7.3.0.zip");

/// The folder the archive keeps the dictionary's files in.
const FOLDER: &str = "lindera-ko-dic";

/// The segmenter over the dictionary, made on first use.
pub(crate) static SEGMENTER: LazyLock<Segmenter> = LazyLock::new(|| {
    let dictionary = read(ARCHIVE).expect(
        "the dictionary compiled into the crate reads: the tests of the crate read the same \
         bytes",
    );
    Segmenter::new(Mode::Normal, dictionary, None)
});

/// Why the dictionary could not be read from an archive.
#[derive(Debug, thiserror::Error)]
pub(crate) enum DictionaryError {
    #[error("reading the archive of the dictionary: {0}")]
    Archive(#[from] ZipError),
    #[error("inflating {file} of the dictionary: {source}")]
    Inflate {
        file: &'static str,
        source: std::io::Error,
    },
    #[error("reading the dictionary: {0}")]
    Lindera(#[from] lindera::error::LinderaError),
}

/// The dictionary in the archive `archive`.
///
/// # Errors
///
/// Fails if the archive is not a ZIP archive, lacks one of the dictionary's files, or
/// holds files lindera 7.3.0 does not read as a dictionary of its format.
pub(crate) fn read(archive: &[u8]) -> Result<Dictionary, DictionaryError> {
    let mut archive = ZipArchive::new(Cursor::new(archive))?;
    let mut file = |name: &'static str| -> Result<Vec<u8>, DictionaryError> {
        let mut entry = archive.by_name(&format!("{FOLDER}/{name}"))?;
        // A capacity only: where the size would not fit, the vector grows as it reads.
        let mut bytes = Vec::with_capacity(usize::try_from(entry.size()).unwrap_or(0));
        entry
            .read_to_end(&mut bytes)
            .map_err(|source| DictionaryError::Inflate { file: name, source })?;
        Ok(bytes)
    };
    let metadata = Metadata::load(&file("metadata.json")?)?;
    metadata.validate_format_version()?;
    let prefix_dictionary = PrefixDictionary::load(
        file("dict.trie")?,
        file("dict.valsidx")?,
        file("dict.vals")?,
        file("dict.wordsidx")?,
        file("dict.words")?,
    )?;
    let connection_cost_matrix = ConnectionCostMatrix::load(file("matrix.mtx")?)?;
    let character_definition = CharacterDefinition::load(&file("char_def.bin")?)?;
    let unknown_dictionary = UnknownDictionary::load(&file("unk.bin")?)?;
    Ok(Dictionary {
        prefix_dictionary: Arc::new(prefix_dictionary),
        connection_cost_matrix: Arc::new(connection_cost_matrix),
        character_definition: Arc::new(character_definition),
        unknown_dictionary: Arc::new(unknown_dictionary),
        metadata: Arc::new(metadata),
    })
}

/// The notice of the dictionary's data as the archive carries it.
///
/// # Errors
///
/// Fails if the archive is not a ZIP archive or has no notice.
#[cfg(test)]
pub(crate) fn notice(archive: &[u8]) -> Result<String, DictionaryError> {
    let mut archive = ZipArchive::new(Cursor::new(archive))?;
    let mut entry = archive.by_name(&format!("{FOLDER}/NOTICE.txt"))?;
    let mut notice = String::new();
    entry
        .read_to_string(&mut notice)
        .map_err(|source| DictionaryError::Inflate {
            file: "NOTICE.txt",
            source,
        })?;
    Ok(notice)
}
