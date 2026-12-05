//! Writes the on-disk result of "Create Project": a single `<name>.qrate`
//! SQLite file in the chosen save folder (see `settings::project` for the v1
//! schema). Replaces the old folder-per-project layout — the file *is* the
//! project.

use std::path::Path;

pub use settings::project::{
    ProjectColumn, ProjectSpec, RowId, RowStructure, SourceKind, StoredNote, write_notes,
    write_row_structure,
};

pub fn sanitize_file_stem(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "Untitled Project".into()
    } else {
        trimmed.into()
    }
}

pub fn project_file_path(save_dir: &str, name: &str) -> std::path::PathBuf {
    Path::new(save_dir).join(format!("{}.qrate", sanitize_file_stem(name)))
}

pub fn name_taken(save_dir: &str, name: &str) -> bool {
    if save_dir.trim().is_empty() || name.trim().is_empty() {
        return false;
    }
    project_file_path(save_dir, name).exists()
}

/// Loads the `.qrate` at `file` and makes it the app-wide current project
/// (what the table and workspace read). Returns the project's display name.
pub fn open_project(file: &Path, cx: &mut gpui::App) -> anyhow::Result<String> {
    #[cfg(not(target_family = "wasm"))]
    let exists = file.exists();
    #[cfg(target_family = "wasm")]
    let exists = settings::web::exists(file);
    anyhow::ensure!(exists, "no project file at {}", file.display());
    let data = settings::project::load_project_file(file)?;
    let project = settings::project::CurrentProject {
        file: file.to_path_buf(),
        data,
    };
    let name = project.display_name();
    cx.set_global(project);
    // Retention is applied on open rather than as entries are written: the History panel holds
    // the page it last read, and pruning underneath it would leave the list pointing at entries
    // that are no longer there.
    if let Some(keep) = settings::history::limit(cx) {
        match settings::history::prune(file, keep) {
            Ok(0) => {}
            Ok(gone) => log::info!("pruned {gone} history entries over the {keep} kept"),
            Err(err) => log::warn!(
                "couldn't apply this project's history retention, so its log still holds \
                 everything: {err}"
            ),
        }
    }
    Ok(name)
}

/// Creates the `<spec.name>.qrate` file in `save_dir`; returns the file path
/// (what the recents list and the launcher show). Row images are re-resolved against
/// `spec.files_folder` every time the project opens, which is why only the path is stored.
pub fn write_project_file(save_dir: &str, spec: &ProjectSpec<'_>) -> anyhow::Result<String> {
    std::fs::create_dir_all(save_dir)?;
    let file = project_file_path(save_dir, spec.name);
    settings::project::create_project_file(&file, spec)?;
    Ok(file.to_string_lossy().to_string())
}
