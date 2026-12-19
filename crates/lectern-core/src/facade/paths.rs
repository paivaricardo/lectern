// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Where the core keeps its files: the library and the cache of images.
//!
//! The interface names no path: it asks for [`Paths::xdg`] and hands the
//! result to the core, which creates the folders when it opens. A test gives
//! temporary folders, or [`Paths::in_memory`].

use std::fmt;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;

use super::FacadeError;

/// The name of the app's folders under the data and cache folders of the
/// user (in a Flatpak, those of the sandbox).
const FOLDER: &str = "lectern";

/// The file of the library, in the data folder.
const LIBRARY_FILE: &str = "library.sqlite";

/// The folder of the cache of images, in the cache folder.
const IMAGES_FOLDER: &str = "images";

/// Where the library lives.
#[derive(Clone, PartialEq, Eq)]
pub enum LibraryPlace {
    /// A file, which the core creates (with its folder) if it is not there.
    File(PathBuf),
    /// In memory, gone when the core closes: for the tests.
    Memory,
}

/// Where the core keeps its files.
#[derive(Clone, PartialEq, Eq)]
pub struct Paths {
    pub library: LibraryPlace,
    /// The folder of the cache of images; it holds only what can be
    /// downloaded again.
    pub images: PathBuf,
}

impl Paths {
    /// The folders of the user: `lectern/library.sqlite` in the data folder
    /// and `lectern/images` in the cache folder.
    /// [`FacadeError::Paths`] when the system names no home folder.
    pub fn xdg() -> Result<Self, FacadeError> {
        let dirs = ProjectDirs::from("", "", FOLDER).ok_or(FacadeError::Paths)?;
        Ok(Self::in_folders(dirs.data_dir(), dirs.cache_dir()))
    }

    /// The same layout under the given data and cache folders.
    pub fn in_folders(data: &Path, cache: &Path) -> Self {
        Self {
            library: LibraryPlace::File(data.join(LIBRARY_FILE)),
            images: cache.join(IMAGES_FOLDER),
        }
    }

    /// A library in the file `library` and a cache in the folder `images`.
    pub fn at(library: impl Into<PathBuf>, images: impl Into<PathBuf>) -> Self {
        Self {
            library: LibraryPlace::File(library.into()),
            images: images.into(),
        }
    }

    /// A library in memory and a cache in the folder `images`.
    pub fn in_memory(images: impl Into<PathBuf>) -> Self {
        Self {
            library: LibraryPlace::Memory,
            images: images.into(),
        }
    }
}

/// Without the paths: they name the user's folders.
impl fmt::Debug for Paths {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Paths").finish_non_exhaustive()
    }
}

impl fmt::Debug for LibraryPlace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(_) => f.write_str("File"),
            Self::Memory => f.write_str("Memory"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_library_is_in_the_data_folder_and_the_images_in_the_cache() {
        let paths = Paths::in_folders(Path::new("/data/lectern"), Path::new("/cache/lectern"));
        assert_eq!(
            paths.library,
            LibraryPlace::File(PathBuf::from("/data/lectern/library.sqlite"))
        );
        assert_eq!(paths.images, PathBuf::from("/cache/lectern/images"));
    }

    #[test]
    fn the_folders_of_the_user_are_named_after_the_app() {
        // Without a home folder there are none, and that is an error, not a
        // panic.
        match Paths::xdg() {
            Ok(Paths {
                library: LibraryPlace::File(file),
                images,
            }) => {
                assert!(file.ends_with("lectern/library.sqlite"), "{file:?}");
                assert!(images.ends_with("lectern/images"), "{images:?}");
            }
            Ok(Paths {
                library: LibraryPlace::Memory,
                ..
            }) => panic!("the folders of the user are on disk"),
            Err(error) => assert_eq!(error, FacadeError::Paths),
        }
    }

    #[test]
    fn a_test_can_choose_its_own_places() {
        let memory = Paths::in_memory("/tmp/images");
        assert_eq!(memory.library, LibraryPlace::Memory);
        let file = Paths::at("/tmp/a.sqlite", "/tmp/images");
        assert_eq!(
            file.library,
            LibraryPlace::File(PathBuf::from("/tmp/a.sqlite"))
        );
    }

    #[test]
    fn the_paths_are_not_in_debug() {
        let shown = format!(
            "{:?}",
            Paths::at("/home/someone/a.sqlite", "/home/someone/images")
        );
        assert!(!shown.contains("someone"));
    }
}
