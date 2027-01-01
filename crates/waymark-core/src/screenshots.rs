//! Screenshots from every instance, in one list.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use serde::Serialize;

use crate::Core;
use crate::error::{Error, Result};
use crate::install::safe_relative;
use crate::trash::{TrashKind, Trashed};

/// The biggest picture the window can send, as base64.
const MOST: usize = 256 * 1024 * 1024;

/// Reads a PNG the window sent as base64, checking that it is one.
fn picture(png_base64: &str) -> Result<Vec<u8>> {
    use base64::Engine;
    let not_a_picture = || Error::Other("that isn't a picture".into());
    if png_base64.len() > MOST {
        return Err(Error::Other("that picture is too big".into()));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(png_base64)
        .map_err(|_| not_a_picture())?;
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Ok(bytes)
    } else {
        Err(not_a_picture())
    }
}

/// Saves a picture the window drew where the player chose, under a .png name.
pub fn save_picture(target: &Path, png_base64: &str) -> Result<()> {
    if !target
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
    {
        return Err(Error::Other(
            "a picture has to be saved as a .png file".into(),
        ));
    }
    crate::atomic::write(target, &picture(png_base64)?)?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Screenshot {
    pub instance: String,
    pub instance_name: String,
    pub file: String,
    pub size: u64,
    /// Seconds since 1970.
    pub modified: u64,
}

impl Core {
    /// Newest first. A shared folder is only listed once.
    pub fn screenshots(&self) -> Result<Vec<Screenshot>> {
        let mut shots = Vec::new();
        let mut seen = HashSet::new();
        for instance in self.instances()? {
            let folder = self.paths.game(&instance.id).join("screenshots");
            let real = fs::canonicalize(&folder).unwrap_or_else(|_| folder.clone());
            if !seen.insert(real) {
                continue;
            }
            let Ok(entries) = fs::read_dir(folder) else {
                continue;
            };
            for entry in entries.flatten() {
                let file = entry.file_name().to_string_lossy().into_owned();
                let Ok(meta) = entry.metadata() else { continue };
                if !meta.is_file() || !file.to_ascii_lowercase().ends_with(".png") {
                    continue;
                }
                let modified = meta
                    .modified()
                    .ok()
                    .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |at| at.as_secs());
                shots.push(Screenshot {
                    instance: instance.id.clone(),
                    instance_name: instance.name.clone(),
                    file,
                    size: meta.len(),
                    modified,
                });
            }
        }
        shots.sort_by_key(|shot| std::cmp::Reverse(shot.modified));
        Ok(shots)
    }

    /// Keeps an edited screenshot beside the one it was made from, which stays as it was.
    /// Gives back the new file's name.
    pub fn save_edited_screenshot(&self, id: &str, file: &str, png_base64: &str) -> Result<String> {
        if safe_relative(file)?.components().count() != 1 {
            return Err(Error::NotFound(file.to_string()));
        }
        let folder = self.paths.game(id).join("screenshots");
        if !folder.join(file).is_file() {
            return Err(Error::NotFound(file.to_string()));
        }
        let bytes = picture(png_base64)?;
        let stem = Path::new(file)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        // An edit of an edit counts up from the same name instead of growing it.
        let stem = match stem.rsplit_once("_edited") {
            Some((first, count))
                if count.trim_start_matches('_').parse::<u32>().is_ok() || count.is_empty() =>
            {
                first
            }
            _ => &stem,
        };
        let name = (1..)
            .map(|count| match count {
                1 => format!("{stem}_edited.png"),
                _ => format!("{stem}_edited_{count}.png"),
            })
            .find(|name| !folder.join(name).exists())
            .expect("there's always another number");
        crate::atomic::write(&folder.join(&name), &bytes)?;
        Ok(name)
    }

    pub fn delete_screenshot(&self, id: &str, file: &str) -> Result<Trashed> {
        if safe_relative(file)?.components().count() != 1 {
            return Err(Error::NotFound(file.to_string()));
        }
        let path = self.paths.game(id).join("screenshots").join(file);
        if !path.is_file() {
            return Err(Error::NotFound(file.to_string()));
        }
        self.send_to_trash(&path, TrashKind::Screenshot, file, Some(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock::Loader;

    fn png(rest: &[u8]) -> String {
        use base64::Engine;
        let bytes = [b"\x89PNG\r\n\x1a\n", rest].concat();
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    #[test]
    fn an_edit_is_a_new_file_and_the_original_stays() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path(), crate::event::silent()).unwrap();
        let one = core
            .register_instance("One", "1.21.4", Loader::default(), "x".into(), None)
            .unwrap();
        let folder = core.paths.game(&one.id).join("screenshots");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("a.png"), b"first").unwrap();

        let save = |file: &str| core.save_edited_screenshot(&one.id, file, &png(b"x"));
        assert_eq!(save("a.png").unwrap(), "a_edited.png");
        assert_eq!(save("a.png").unwrap(), "a_edited_2.png");
        assert_eq!(save("a_edited_2.png").unwrap(), "a_edited_3.png");
        assert_eq!(fs::read(folder.join("a.png")).unwrap(), b"first");
        assert!(save("../a.png").is_err());
        assert!(save("missing.png").is_err());
        assert!(
            core.save_edited_screenshot(&one.id, "a.png", "bm90IGEgcG5n")
                .is_err()
        );
    }

    #[test]
    fn a_picture_only_goes_to_a_png_file() {
        let dir = tempfile::tempdir().unwrap();
        assert!(save_picture(&dir.path().join("a.bat"), &png(b"")).is_err());
        assert!(save_picture(&dir.path().join("a.png"), "eA==").is_err());
        save_picture(&dir.path().join("a.png"), &png(b"")).unwrap();
        assert!(dir.path().join("a.png").is_file());
    }

    #[test]
    fn lists_every_instance_and_a_deleted_shot_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::new(dir.path(), crate::event::silent()).unwrap();
        let first = core
            .register_instance("One", "1.21.4", Loader::default(), "x".into(), None)
            .unwrap();
        let second = core
            .register_instance("Two", "1.21.4", Loader::default(), "x".into(), None)
            .unwrap();
        for (instance, name) in [(&first, "a.png"), (&second, "b.png")] {
            let folder = core.paths.game(&instance.id).join("screenshots");
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join(name), b"png").unwrap();
            fs::write(folder.join("notes.txt"), b"text").unwrap();
        }
        assert_eq!(core.screenshots().unwrap().len(), 2);

        let item = core.delete_screenshot(&first.id, "a.png").unwrap();
        assert_eq!(core.screenshots().unwrap().len(), 1);
        core.restore_trashed(&item.id).unwrap();
        assert_eq!(core.screenshots().unwrap().len(), 2);

        assert!(
            core.delete_screenshot(&first.id, "../../instance.toml")
                .is_err()
        );
    }
}
