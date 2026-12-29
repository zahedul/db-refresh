//! Which file on this Mac belongs to which dump in S3.

use std::path::{Path, PathBuf};

use crate::aws::s3::DumpFile;
use crate::constants::DUMP_EXTENSION;
use crate::database::target::DatabaseTarget;
use crate::dump_name::{add_group_prefix, extract_dump_group};
use crate::local_files::LocalDump;
use crate::settings::Settings;

/// The local file for a dump in S3, whether or not it was downloaded yet.
#[derive(Clone, Debug, PartialEq)]
pub struct LocalCopy {
    pub file_name: String,
    pub path: PathBuf,
    /// The file is there, complete and not older than the dump in S3.
    pub is_complete: bool,
}

/// The name used before for this dump wins, so it isn't downloaded twice. A new dump gets
/// the database's prefix and a name no other file is using.
pub fn find_local_copy(
    settings: &Settings,
    bucket: &str,
    dump: &DumpFile,
    dump_group: &str,
) -> LocalCopy {
    let build_copy = |file_name: String| {
        let path = settings.download_path_for(&file_name);
        LocalCopy {
            is_complete: is_copy_of(&path, dump),
            file_name,
            path,
        }
    };
    if let Some(recorded_name) = find_recorded_name(settings, bucket, &dump.key) {
        return build_copy(recorded_name.to_string());
    }

    let wanted_name = if dump_group.is_empty() {
        dump.file_name().to_string()
    } else {
        add_group_prefix(dump_group, dump.file_name())
    };
    let is_free = |copy: &LocalCopy| {
        let is_other_dump = settings
            .downloaded_files
            .values()
            .any(|name| name.eq_ignore_ascii_case(&copy.file_name));
        !copy.path.exists() || (copy.is_complete && !is_other_dump)
    };
    let mut copy = build_copy(wanted_name.clone());
    let mut number = 2;
    while !is_free(&copy) {
        copy = build_copy(add_number(&wanted_name, number));
        number += 1;
    }
    copy
}

/// Records where a dump was saved, and forgets any dump the file held before.
pub fn remember_local_name(settings: &mut Settings, bucket: &str, key: &str, file_name: String) {
    settings
        .downloaded_files
        .retain(|origin, name| *name != file_name && origin != key);
    settings
        .downloaded_files
        .insert(build_origin(bucket, key), file_name);
}

/// Whether a local dump belongs to `target`: by its prefix, or because it was downloaded
/// from the target's source. Everything matches while there is nothing to match by.
pub fn is_dump_of_target(settings: &Settings, target: &DatabaseTarget, file_name: &str) -> bool {
    let source = &target.dump_source;
    if target.dump_group.is_empty() && !source.is_configured() {
        return true;
    }
    let has_target_prefix = !target.dump_group.is_empty()
        && extract_dump_group(file_name)
            .is_some_and(|group| group.eq_ignore_ascii_case(&target.dump_group));
    if has_target_prefix {
        return true;
    }
    if !source.is_configured() {
        return false;
    }
    let bucket_start = build_origin(&source.bucket, "");
    settings
        .downloaded_files
        .iter()
        .filter(|(_, name)| *name == file_name)
        .any(|(origin, _)| {
            let key = origin.strip_prefix(&bucket_start).unwrap_or(origin);
            key.starts_with(&source.folder_prefix)
                && key
                    .to_lowercase()
                    .contains(&source.name_filter.to_lowercase())
        })
}

fn build_origin(bucket: &str, key: &str) -> String {
    format!("s3://{bucket}/{key}")
}

fn find_recorded_name<'a>(settings: &'a Settings, bucket: &str, key: &str) -> Option<&'a str> {
    settings
        .downloaded_files
        .get(&build_origin(bucket, key))
        // Saved before the bucket was part of the record.
        .or_else(|| settings.downloaded_files.get(key))
        .map(String::as_str)
}

/// Same size and not older: a dump replaced in S3 under the same name must be fetched again.
fn is_copy_of(path: &Path, dump: &DumpFile) -> bool {
    let Some(local) = LocalDump::from_path(path) else {
        return false;
    };
    let is_older = matches!(
        (local.modified_epoch_secs, dump.last_modified_epoch_secs),
        (Some(local_time), Some(s3_time)) if local_time < s3_time
    );
    local.size_bytes == dump.size_bytes && !is_older
}

/// `("2026.dump", 2)` -> `"2026-2.dump"`
fn add_number(file_name: &str, number: u32) -> String {
    let suffix = format!(".{DUMP_EXTENSION}");
    match file_name.strip_suffix(&suffix) {
        Some(stem) => format!("{stem}-{number}{suffix}"),
        None => format!("{file_name}-{number}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use std::time::{Duration, UNIX_EPOCH};

    const BACKED_UP: i64 = 1_763_611_396;

    fn settings_in(test_name: &str) -> Settings {
        let folder = std::env::temp_dir().join(format!("decant-copies-{test_name}"));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        Settings {
            custom_download_folder: Some(folder),
            ..Settings::default()
        }
    }

    fn dump(key: &str, size_bytes: u64) -> DumpFile {
        DumpFile {
            key: key.to_string(),
            size_bytes,
            last_modified_epoch_secs: Some(BACKED_UP),
        }
    }

    fn write_dump(settings: &Settings, name: &str, size_bytes: u64, modified: i64) {
        let file = File::create(settings.download_path_for(name)).unwrap();
        file.set_len(size_bytes).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(modified as u64))
            .unwrap();
    }

    #[test]
    fn a_new_dump_gets_the_database_prefix() {
        let settings = settings_in("prefix");
        let copy = find_local_copy(&settings, "b", &dump("x/2026.dump", 5), "prod");
        assert_eq!(copy.file_name, "prod_2026.dump");
        assert!(!copy.is_complete);
    }

    #[test]
    fn a_recorded_dump_is_found_under_its_own_name() {
        let mut settings = settings_in("recorded");
        remember_local_name(&mut settings, "b", "x/2026.dump", "mine.dump".to_string());
        write_dump(&settings, "mine.dump", 5, BACKED_UP);
        let copy = find_local_copy(&settings, "b", &dump("x/2026.dump", 5), "prod");
        assert_eq!(
            (copy.file_name.as_str(), copy.is_complete),
            ("mine.dump", true)
        );
    }

    #[test]
    fn same_named_dumps_from_other_folders_never_share_a_file() {
        let mut settings = settings_in("clash");
        remember_local_name(
            &mut settings,
            "b",
            "prod/2026.dump",
            "2026.dump".to_string(),
        );
        write_dump(&settings, "2026.dump", 5, BACKED_UP);

        let same_size = find_local_copy(&settings, "b", &dump("stg/2026.dump", 5), "");
        assert_eq!(
            (same_size.file_name.as_str(), same_size.is_complete),
            ("2026-2.dump", false)
        );
        let other_bucket = find_local_copy(&settings, "other", &dump("prod/2026.dump", 5), "");
        assert_eq!(other_bucket.file_name, "2026-2.dump");
    }

    #[test]
    fn a_dump_replaced_in_s3_is_downloaded_again() {
        let mut settings = settings_in("replaced");
        remember_local_name(&mut settings, "b", "latest.dump", "latest.dump".to_string());
        write_dump(&settings, "latest.dump", 5, BACKED_UP - 60);
        let copy = find_local_copy(&settings, "b", &dump("latest.dump", 5), "");
        assert_eq!(
            (copy.file_name.as_str(), copy.is_complete),
            ("latest.dump", false)
        );
    }

    #[test]
    fn names_recorded_before_buckets_were_saved_still_count() {
        let mut settings = settings_in("legacy");
        settings
            .downloaded_files
            .insert("x/2026.dump".to_string(), "old.dump".to_string());
        write_dump(&settings, "old.dump", 5, BACKED_UP);
        let copy = find_local_copy(&settings, "b", &dump("x/2026.dump", 5), "");
        assert_eq!(
            (copy.file_name.as_str(), copy.is_complete),
            ("old.dump", true)
        );
    }

    #[test]
    fn replacing_a_file_forgets_the_dump_it_held() {
        let mut settings = settings_in("forget");
        remember_local_name(&mut settings, "b", "one.dump", "same.dump".to_string());
        remember_local_name(&mut settings, "b", "two.dump", "same.dump".to_string());
        assert_eq!(settings.downloaded_files.len(), 1);
        assert!(settings.downloaded_files.contains_key("s3://b/two.dump"));
    }

    #[test]
    fn local_dumps_are_matched_by_prefix_or_origin() {
        let mut settings = settings_in("belongs");
        remember_local_name(&mut settings, "b", "prod/1.dump", "1.dump".to_string());
        remember_local_name(&mut settings, "b", "stg/2.dump", "2.dump".to_string());
        let mut target = DatabaseTarget {
            dump_group: "prod".to_string(),
            ..DatabaseTarget::default()
        };
        target.dump_source.profile = "default".to_string();
        target.dump_source.bucket = "b".to_string();
        target.dump_source.folder_prefix = "prod/".to_string();

        assert!(is_dump_of_target(&settings, &target, "prod_9.dump"));
        assert!(is_dump_of_target(&settings, &target, "1.dump"));
        assert!(!is_dump_of_target(&settings, &target, "2.dump"));
        assert!(!is_dump_of_target(&settings, &target, "unknown.dump"));
        // Nothing to match by yet, so nothing is hidden.
        assert!(is_dump_of_target(
            &settings,
            &DatabaseTarget::default(),
            "unknown.dump"
        ));
    }
}
