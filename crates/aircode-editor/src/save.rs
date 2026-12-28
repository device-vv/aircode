use super::{Document, DocumentError, MAX_FILE_BYTES, io_error};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

pub(super) fn read_text(path: &Path) -> Result<String, DocumentError> {
    let file = File::open(path).map_err(io_error)?;
    let meta = file.metadata().map_err(io_error)?;
    if !meta.is_file() {
        return Err(DocumentError::Io("Expected a regular file".into()));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(DocumentError::TooLarge(meta.len()));
    }
    let mut text = String::with_capacity(meta.len() as usize);
    file.take(MAX_FILE_BYTES + 1)
        .read_to_string(&mut text)
        .map_err(io_error)?;
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err(DocumentError::TooLarge(text.len() as u64));
    }
    Ok(text)
}

/// A confirmation applies only to the exact disk version the user was warned about.
pub struct DiskChange {
    path: PathBuf,
    text: Option<String>,
}

impl std::fmt::Debug for DiskChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiskChange")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl DiskChange {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn deleted(&self) -> bool {
        self.text.is_none()
    }
}

fn disk_text(path: &Path) -> Result<Option<String>, DocumentError> {
    match fs::symlink_metadata(path) {
        Ok(info) if info.is_file() => read_text(path).map(Some),
        Ok(_) => Err(DocumentError::Io("Save to a regular file instead".into())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_error(e)),
    }
}

impl Document {
    pub fn save_as(&mut self, path: impl AsRef<Path>) -> Result<(), DocumentError> {
        let path = path.as_ref();
        let same_target = self.path.as_deref().is_some_and(|open| {
            open == path
                || fs::canonicalize(open)
                    .ok()
                    .is_some_and(|p| fs::canonicalize(path).ok() == Some(p))
        });
        let destination = if same_target {
            self.path.clone().expect("existing document path")
        } else {
            path.to_owned()
        };
        let disk = disk_text(&destination)?;
        if same_target
            && disk.as_deref() != Some(&self.saved_text)
            && disk.as_deref() != Some(&self.text)
        {
            return Err(DocumentError::ChangedOnDisk(DiskChange {
                path: destination,
                text: disk,
            }));
        }
        self.save_checked(&destination, disk.as_deref())
    }

    pub fn resolve_save(&mut self, change: &DiskChange) -> Result<(), DocumentError> {
        if self.path.as_deref() != Some(change.path()) {
            return Err(DocumentError::Io("The document path changed".into()));
        }
        self.save_checked(change.path(), change.text.as_deref())
    }

    fn save_checked(&mut self, path: &Path, expected: Option<&str>) -> Result<(), DocumentError> {
        if self.text.len() as u64 > MAX_FILE_BYTES {
            return Err(DocumentError::TooLarge(self.text.len() as u64));
        }
        if expected != Some(&self.text) {
            let directory = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let mut file = tempfile::Builder::new()
                .prefix(".aircode-save-")
                .tempfile_in(directory)
                .map_err(io_error)?;
            file.write_all(self.text.as_bytes()).map_err(io_error)?;
            if expected.is_some() {
                let meta = fs::symlink_metadata(path).map_err(io_error)?;
                if !meta.is_file() || meta.permissions().readonly() {
                    return Err(DocumentError::Io(
                        "The destination is read-only or not a regular file".into(),
                    ));
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    file.as_file()
                        .set_permissions(fs::Permissions::from_mode(
                            meta.permissions().mode() & 0o777,
                        ))
                        .map_err(io_error)?;
                }
            }
            file.as_file().sync_all().map_err(io_error)?;
            let current = disk_text(path)?;
            if current.as_deref() != expected {
                return Err(DocumentError::ChangedOnDisk(DiskChange {
                    path: path.to_owned(),
                    text: current,
                }));
            }
            if expected.is_some() {
                replace_existing(file, path).map_err(io_error)?;
            } else {
                file.persist_noclobber(path)
                    .map_err(|error| io_error(error.error))?;
            }
        } else {
            let current = disk_text(path)?;
            if current.as_deref() != expected {
                return Err(DocumentError::ChangedOnDisk(DiskChange {
                    path: path.to_owned(),
                    text: current,
                }));
            }
        }
        self.path = Some(path.canonicalize().unwrap_or_else(|_| path.to_owned()));
        self.saved_text.clone_from(&self.text);
        Ok(())
    }
}

#[cfg(not(windows))]
fn replace_existing(file: NamedTempFile, path: &Path) -> io::Result<()> {
    file.persist(path).map(|_| ()).map_err(|error| error.error)
}

#[cfg(windows)]
fn replace_existing(file: NamedTempFile, path: &Path) -> io::Result<()> {
    use std::{os::windows::ffi::OsStrExt, ptr};
    use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let temporary = file.into_temp_path();
    let dest = wide(path);
    let source = wide(&temporary);
    // SAFETY: both UTF-16 paths are terminated, valid and live for the call.
    // Flags 0 preserves the original DACL and fails if it cannot be merged.
    let ok = unsafe {
        ReplaceFileW(
            dest.as_ptr(),
            source.as_ptr(),
            ptr::null(),
            0,
            ptr::null(),
            ptr::null(),
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_edits_require_a_fresh_choice_and_preserve_undo() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("я.rs");
        fs::write(&path, "1").unwrap();
        let mut doc = Document::open(&path).unwrap();
        doc.replace_range(0..1, "mine").unwrap();
        fs::write(&path, "other").unwrap();
        let Err(DocumentError::ChangedOnDisk(first)) = doc.save_as(&path) else {
            panic!()
        };
        assert_eq!(fs::read_to_string(&path).unwrap(), "other");
        assert!(doc.is_modified());
        fs::write(&path, "again").unwrap();
        let Err(DocumentError::ChangedOnDisk(next)) = doc.resolve_save(&first) else {
            panic!()
        };
        assert_eq!(fs::read_to_string(&path).unwrap(), "again");
        doc.resolve_save(&next).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
        assert!(!doc.is_modified());
        assert!(!doc.reload_clean().unwrap());
        assert!(doc.undo());
        assert_eq!(doc.text(), "1");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn removed_file_is_never_silently_recreated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gone.py");
        fs::write(&path, "original").unwrap();
        let mut doc = Document::open(&path).unwrap();
        fs::remove_file(&path).unwrap();
        let Err(DocumentError::ChangedOnDisk(change)) = doc.save() else {
            panic!()
        };
        assert!(change.deleted() && !path.exists());
        doc.resolve_save(&change).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "original");
    }

    #[cfg(unix)]
    #[test]
    fn script_permissions_survive_replacement() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("check.sh");
        fs::write(&path, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();
        let mut doc = Document::open(&path).unwrap();
        doc.replace_selection("echo OK\n").unwrap();
        doc.save().unwrap();
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o750
        );
    }
}
