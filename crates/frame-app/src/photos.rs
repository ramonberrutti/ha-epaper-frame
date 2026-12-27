//! Finds photos in the media folder.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

const PHOTO_TYPES: [&str; 4] = ["jpg", "jpeg", "png", "webp"];
const HEIC_TYPES: [&str; 2] = ["heic", "heif"];

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Album {
    /// File names, sorted.
    pub photos: Vec<String>,
    /// How many iPhone HEIC files were left out.
    pub heic: usize,
}

/// Photos directly in the folder. Those in subfolders, such as `special`, are
/// only shown when asked for by name.
pub fn album(folder: &Path) -> io::Result<Album> {
    let mut album = Album::default();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.starts_with('.') || !entry.path().is_file() {
            continue;
        }
        let extension = Path::new(&name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if PHOTO_TYPES.contains(&extension.as_str()) {
            album.photos.push(name);
        } else if HEIC_TYPES.contains(&extension.as_str()) {
            album.heic += 1;
        }
    }
    album.photos.sort();
    Ok(album)
}

/// Every photo once, starting after the one shown last.
pub fn in_turn(photos: &[String], last: Option<&str>) -> Vec<String> {
    let start = last.map_or(0, |last| photos.partition_point(|p| p.as_str() <= last));
    let (before, after) = photos.split_at(start);
    after.iter().chain(before).cloned().collect()
}

/// The path of a photo asked for by name, only if it is inside the folder.
pub fn find(folder: &Path, name: &str) -> Option<PathBuf> {
    let relative = Path::new(name);
    let plain = relative
        .components()
        .all(|c| matches!(c, Component::Normal(_)));
    if name.is_empty() || !plain {
        return None;
    }
    // Follows links, so that one can't lead outside the folder.
    let folder = folder.canonicalize().ok()?;
    let path = folder.join(relative).canonicalize().ok()?;
    (path.starts_with(&folder) && path.is_file()).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn album_has_only_photos_in_the_folder_itself() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        fs::create_dir_all(root.join("special")).unwrap();
        fs::create_dir_all(root.join("folder.jpg")).unwrap();
        for name in [
            "b.JPG",
            "a.webp",
            "c.heic",
            ".hidden.jpg",
            "notes.txt",
            "special/rain.jpg",
        ] {
            fs::write(root.join(name), "").unwrap();
        }
        assert_eq!(
            album(root).unwrap(),
            Album {
                photos: vec!["a.webp".into(), "b.JPG".into()],
                heic: 1
            }
        );
    }

    #[test]
    fn takes_turns() {
        let photos = ["a", "b", "c"].map(String::from);
        assert_eq!(in_turn(&photos, None), ["a", "b", "c"]);
        assert_eq!(in_turn(&photos, Some("a")), ["b", "c", "a"]);
        assert_eq!(in_turn(&photos, Some("c")), ["a", "b", "c"]);
        assert_eq!(
            in_turn(&photos, Some("bb")),
            ["c", "a", "b"],
            "deleted photo"
        );
        assert!(in_turn(&[], Some("a")).is_empty());
    }

    #[test]
    fn find_stays_inside_the_folder() {
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("frame");
        fs::create_dir_all(root.join("special")).unwrap();
        fs::write(outer.path().join("secret.jpg"), "").unwrap();
        fs::write(root.join("special/rain.jpg"), "").unwrap();
        std::os::unix::fs::symlink(outer.path().join("secret.jpg"), root.join("link.jpg")).unwrap();

        assert!(find(&root, "special/rain.jpg").is_some());
        let absolute = outer.path().join("secret.jpg");
        let absolute = absolute.to_str().unwrap();
        for name in [
            "",
            "special",
            "missing.jpg",
            "../secret.jpg",
            "special/../../secret.jpg",
            "link.jpg",
            absolute,
        ] {
            assert_eq!(find(&root, name), None, "{name:?}");
        }
    }
}
