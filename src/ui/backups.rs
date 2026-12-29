//! Backup lists of the database pages, remembered per S3 source.

use std::collections::HashMap;

use dioxus::core::spawn_forever;
use dioxus::prelude::*;

use crate::aws::s3::{SearchRequest, SearchResult, search_dump_files};
use crate::database::target::DumpSource;
use crate::error::AppError;
use crate::ui::state::SearchState;

/// Keyed by source, not by database: a slow reply can only land under the source it was
/// asked for, whichever database is on screen by then.
pub type BackupsBySource = HashMap<DumpSource, SearchState>;

/// Lists the source's backups in the background; ignored while that is already happening.
pub fn load_backups(mut backups: Signal<BackupsBySource>, source: DumpSource) {
    let is_loading = backups
        .peek()
        .get(&source)
        .is_some_and(SearchState::is_searching);
    if is_loading {
        return;
    }
    backups
        .write()
        .insert(source.clone(), SearchState::Searching);
    // Tied to the app, so switching databases does not leave a list loading forever.
    spawn_forever(async move {
        let outcome = search_dump_files(SearchRequest::from(&source)).await;
        store_outcome(&mut backups.write(), source, outcome);
    });
}

/// Loads a list that was never loaded, or that failed the last time.
pub fn load_missing_backups(backups: Signal<BackupsBySource>, source: DumpSource) {
    if matches!(backups.peek().get(&source), Some(SearchState::Found(_))) {
        return;
    }
    load_backups(backups, source);
}

pub fn store_outcome(
    backups: &mut BackupsBySource,
    source: DumpSource,
    outcome: Result<SearchResult, AppError>,
) {
    backups.insert(source, SearchState::from(outcome));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(folder: &str) -> DumpSource {
        DumpSource {
            profile: "default".to_string(),
            bucket: "my-backups".to_string(),
            folder_prefix: folder.to_string(),
            ..DumpSource::default()
        }
    }

    #[test]
    fn late_replies_stay_with_the_source_they_were_asked_for() {
        let (first, second) = (source("prod/"), source("stg/"));
        let found = SearchResult {
            request: SearchRequest::from(&second),
            dump_files: Vec::new(),
            is_truncated: false,
        };
        let mut backups = BackupsBySource::new();

        store_outcome(&mut backups, second.clone(), Ok(found.clone()));
        store_outcome(&mut backups, first.clone(), Err(AppError::MissingBucket));

        assert_eq!(backups[&second], SearchState::Found(found));
        assert_eq!(
            backups[&first],
            SearchState::Failed(AppError::MissingBucket)
        );
    }
}
