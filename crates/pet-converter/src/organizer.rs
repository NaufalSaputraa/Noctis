use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::{is_unc_path, ConverterError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FolderCategory {
    Images,
    Audio,
    Video,
    Documents,
    Archives,
    Installers,
    Code,
    Others,
}

impl FolderCategory {
    pub fn folder_name(self) -> &'static str {
        match self {
            Self::Images => "Images",
            Self::Audio => "Audio",
            Self::Video => "Video",
            Self::Documents => "Documents",
            Self::Archives => "Archives",
            Self::Installers => "Installers",
            Self::Code => "Code",
            Self::Others => "Others",
        }
    }

    pub fn classify(path: &Path) -> Self {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" | "ico" | "avif" => {
                Self::Images
            }
            "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "opus" => Self::Audio,
            "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" => Self::Video,
            "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "csv"
            | "rtf" => Self::Documents,
            "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "petpack" => Self::Archives,
            "exe" | "msi" | "msix" | "appx" | "dmg" | "deb" => Self::Installers,
            "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go" | "cs" | "java" | "json" | "toml"
            | "yaml" | "yml" | "html" | "css" | "sql" | "sh" | "ps1" => Self::Code,
            _ => Self::Others,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedMove {
    pub from: PathBuf,
    pub to: PathBuf,
    pub category: FolderCategory,
}

#[derive(Debug, Clone)]
pub struct FolderPlan {
    pub root: PathBuf,
    pub moves: Vec<PlannedMove>,
    pub folder_count: usize,
}

#[derive(Debug, Clone)]
pub struct FolderUndoManifest {
    pub root: PathBuf,
    /// `(original_path, moved_path)` pairs in execution order.
    pub moved_pairs: Vec<(PathBuf, PathBuf)>,
    pub created_dirs: Vec<PathBuf>,
    /// Sources that could not be moved; execution continues past failures
    /// so already-moved files always remain undoable via this manifest.
    pub failed: Vec<PathBuf>,
}

fn unique_dest_in_dir(dir: &Path, file_name: &str, reserved: &mut BTreeSet<PathBuf>) -> Option<PathBuf> {
    let base = dir.join(file_name);
    if !base.exists() && !reserved.contains(&base) {
        reserved.insert(base.clone());
        return Some(base);
    }
    let path = Path::new(file_name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = path.extension().and_then(|e| e.to_str());
    for n in 1..10_000u32 {
        let candidate_name = match ext {
            Some(e) => format!("{stem}_{n}.{e}"),
            None => format!("{stem}_{n}"),
        };
        let candidate = dir.join(candidate_name);
        if !candidate.exists() && !reserved.contains(&candidate) {
            reserved.insert(candidate.clone());
            return Some(candidate);
        }
    }
    // Never fall back to an existing path: that would overwrite user data.
    None
}

/// Non-recursively plans Smart Folder Organization without touching existing subfolders.
pub fn plan_folder_organization(folder: &Path) -> Result<FolderPlan, ConverterError> {
    if is_unc_path(folder) {
        return Err(ConverterError::UncPathRejected(folder.display().to_string()));
    }
    if !folder.is_dir() {
        return Err(ConverterError::InvalidPath(format!(
            "Not a directory: {}",
            folder.display()
        )));
    }
    let mut moves = Vec::new();
    let mut categories = BTreeSet::new();
    let mut reserved = BTreeSet::new();

    let entries = fs::read_dir(folder).map_err(|e| ConverterError::Io(e.to_string()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let category = FolderCategory::classify(&path);
        let dest_dir = folder.join(category.folder_name());
        let Some(dest) = unique_dest_in_dir(&dest_dir, name, &mut reserved) else {
            continue;
        };
        categories.insert(category);
        moves.push(PlannedMove {
            from: path,
            to: dest,
            category,
        });
    }

    Ok(FolderPlan {
        root: folder.to_path_buf(),
        moves,
        folder_count: categories.len(),
    })
}

/// Executes a previously previewed `FolderPlan`, returning a reversible `FolderUndoManifest`.
pub fn execute_folder_plan(plan: &FolderPlan) -> Result<FolderUndoManifest, ConverterError> {
    let mut moved_pairs = Vec::with_capacity(plan.moves.len());
    let mut created_dirs = Vec::new();
    let mut failed = Vec::new();
    // Re-reserve destinations at execution time: a file that appeared at a
    // planned destination after planning must never be overwritten
    // (fs::rename replaces existing files on Windows).
    let mut reserved: BTreeSet<PathBuf> = BTreeSet::new();

    for mv in &plan.moves {
        if !mv.from.exists() {
            continue;
        }
        let Some(parent) = mv.to.parent() else {
            failed.push(mv.from.clone());
            continue;
        };
        if !parent.exists() {
            match fs::create_dir_all(parent) {
                Ok(()) => created_dirs.push(parent.to_path_buf()),
                Err(_) => {
                    failed.push(mv.from.clone());
                    continue;
                }
            }
        }
        let Some(name) = mv.to.file_name().and_then(|n| n.to_str()) else {
            failed.push(mv.from.clone());
            continue;
        };
        let Some(dest) = unique_dest_in_dir(parent, name, &mut reserved) else {
            failed.push(mv.from.clone());
            continue;
        };
        match fs::rename(&mv.from, &dest) {
            Ok(()) => moved_pairs.push((mv.from.clone(), dest)),
            Err(_) => failed.push(mv.from.clone()),
        }
    }

    if moved_pairs.is_empty() && !failed.is_empty() {
        return Err(ConverterError::Io(format!(
            "could not move {} file(s)",
            failed.len()
        )));
    }
    Ok(FolderUndoManifest {
        root: plan.root.clone(),
        moved_pairs,
        created_dirs,
        failed,
    })
}

/// Reverts every file move recorded in `FolderUndoManifest` and removes empty organizer folders.
pub fn undo_folder_organization(manifest: &FolderUndoManifest) -> Result<usize, ConverterError> {
    let mut restored = 0usize;
    for (orig, moved) in manifest.moved_pairs.iter().rev() {
        if moved.exists() && !orig.exists() {
            fs::rename(moved, orig).map_err(|e| ConverterError::Io(e.to_string()))?;
            restored += 1;
        }
    }
    for dir in manifest.created_dirs.iter().rev() {
        if dir.is_dir() {
            let is_empty = fs::read_dir(dir)
                .map(|mut it| it.next().is_none())
                .unwrap_or(false);
            if is_empty {
                let _ = fs::remove_dir(dir);
            }
        }
    }
    Ok(restored)
}
