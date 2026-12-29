//! Finds the PostgreSQL command line tools a restore needs.

use std::env;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::constants::{PG_RESTORE_TOOL, POSTGRES_TOOL_DIRS, PSQL_TOOL};

/// Where each tool is installed; `None` when it is missing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PostgresTools {
    pub pg_restore: Option<PathBuf>,
    pub psql: Option<PathBuf>,
}

impl PostgresTools {
    /// Looks in the same folders, in the same order, as a restore does.
    pub fn find() -> Self {
        let path_variable = env::var_os("PATH").unwrap_or_default();
        let folders: Vec<PathBuf> = POSTGRES_TOOL_DIRS
            .iter()
            .map(PathBuf::from)
            .chain(env::split_paths(&path_variable))
            .collect();
        Self::find_in(&folders)
    }

    fn find_in(folders: &[PathBuf]) -> Self {
        let find_tool = |name: &str| {
            folders
                .iter()
                .map(|folder| folder.join(name))
                .find(|candidate| is_executable(candidate))
        };
        Self {
            pg_restore: find_tool(PG_RESTORE_TOOL),
            psql: find_tool(PSQL_TOOL),
        }
    }

    pub fn is_complete(&self) -> bool {
        self.pg_restore.is_some() && self.psql.is_some()
    }

    /// `None` when both tools are installed.
    pub fn describe_missing(&self) -> Option<String> {
        match (&self.pg_restore, &self.psql) {
            (Some(_), Some(_)) => None,
            (None, None) => Some(format!(
                "{PG_RESTORE_TOOL} and {PSQL_TOOL} are not installed."
            )),
            (None, _) => Some(format!("{PG_RESTORE_TOOL} is not installed.")),
            (_, None) => Some(format!("{PSQL_TOOL} is not installed.")),
        }
    }

    /// The distinct folders the installed tools are in.
    pub fn folders(&self) -> Vec<&Path> {
        let mut folders: Vec<&Path> = [&self.pg_restore, &self.psql]
            .into_iter()
            .flatten()
            .filter_map(|tool| tool.parent())
            .collect();
        folders.dedup();
        folders
    }
}

fn is_executable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn only_executable_files_count_and_earlier_folders_win() {
        let root = std::env::temp_dir().join("decant-tools");
        let _ = fs::remove_dir_all(&root);
        let (first, second) = (root.join("first"), root.join("second"));
        for (folder, mode) in [(&first, 0o644), (&second, 0o755)] {
            fs::create_dir_all(folder).unwrap();
            fs::write(folder.join("psql"), "").unwrap();
            fs::set_permissions(folder.join("psql"), fs::Permissions::from_mode(mode)).unwrap();
        }
        let folders = [first, second.clone()];

        let tools = PostgresTools::find_in(&folders);

        assert_eq!(tools.psql, Some(second.join("psql")));
        assert_eq!(tools.pg_restore, None);
        assert!(!tools.is_complete());
        assert_eq!(
            tools.describe_missing().as_deref(),
            Some("pg_restore is not installed.")
        );
        assert_eq!(
            PostgresTools::default().describe_missing().as_deref(),
            Some("pg_restore and psql are not installed.")
        );
        fs::remove_dir_all(&root).unwrap();
    }
}
