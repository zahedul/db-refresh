//! What a restore will use: a file on this Mac, or one downloaded from S3 first.

use std::path::PathBuf;

use crate::aws::download::DownloadRequest;
use crate::aws::s3::DumpFile;
use crate::local_copies::find_local_copy;
use crate::local_files::LocalDump;
use crate::settings::Settings;

/// A dump in S3 and where it was listed.
#[derive(Clone, Debug, PartialEq)]
pub struct S3Dump {
    pub profile: String,
    pub bucket: String,
    pub file: DumpFile,
}

/// The dump the user asked to restore.
#[derive(Clone, Debug, PartialEq)]
pub enum DumpChoice {
    /// The newest dump of the database's source, found by a fresh search.
    Newest,
    S3(S3Dump),
    Local(LocalDump),
}

#[derive(Clone, Debug, PartialEq)]
pub struct DumpPlan {
    pub file_name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub backed_up_epoch_secs: Option<i64>,
    /// `None` when the dump is already on this Mac.
    pub download: Option<DownloadRequest>,
}

impl DumpPlan {
    pub fn for_local(dump: &LocalDump) -> Self {
        Self {
            file_name: dump.file_name.clone(),
            path: dump.path.clone(),
            size_bytes: dump.size_bytes,
            backed_up_epoch_secs: dump.modified_epoch_secs,
            download: None,
        }
    }

    pub fn for_s3(settings: &Settings, dump: &S3Dump, dump_group: &str) -> Self {
        let copy = find_local_copy(settings, &dump.bucket, &dump.file, dump_group);
        let download = (!copy.is_complete).then(|| DownloadRequest {
            profile: dump.profile.clone(),
            bucket: dump.bucket.clone(),
            key: dump.file.key.clone(),
            destination: copy.path.clone(),
        });
        Self {
            file_name: copy.file_name,
            path: copy.path,
            size_bytes: dump.file.size_bytes,
            backed_up_epoch_secs: dump.file.last_modified_epoch_secs,
            download,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dump_that_is_not_here_is_downloaded_to_where_it_is_restored_from() {
        let settings = Settings {
            custom_download_folder: Some(PathBuf::from("/definitely/missing")),
            ..Settings::default()
        };
        let dump = S3Dump {
            profile: "default".to_string(),
            bucket: "my-backups".to_string(),
            file: DumpFile {
                key: "prod/2026.dump".to_string(),
                size_bytes: 5,
                last_modified_epoch_secs: None,
            },
        };

        let plan = DumpPlan::for_s3(&settings, &dump, "prod");

        assert_eq!(plan.file_name, "prod_2026.dump");
        let download = plan.download.unwrap();
        assert_eq!(download.destination, plan.path);
        assert_eq!(download.key, "prod/2026.dump");
    }
}
