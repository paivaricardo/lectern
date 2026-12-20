// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Where the core keeps its files: the library, the fonts that the owner
//! imported, the cache of images and the cache of lookups.
//!
//! The interface names no path of the user's: it asks for [`Paths::xdg`] and
//! hands the result to the core, which creates the folders when it opens. A
//! test gives temporary folders, or [`Paths::in_memory`].
//!
//! Two folders are not the user's but the package's, which the manifests
//! install under `PKGDATADIR` (`/app/share/lectern` in the Flatpak): the
//! reader's own files and the fonts that ship. The one place that knows
//! `PKGDATADIR` is the interface, which gives it to [`Paths::with_pkgdatadir`];
//! that is the only way either folder is found, in the app and in development.
//! A folder that is not there is not an error of the start: the file asked of it
//! is missing.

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

/// The folder of the cache of lookups (what Wiktionary and Wikipedia answered),
/// in the cache folder.
const LOOKUPS_FOLDER: &str = "lookups";

/// The folder of the fonts that the owner imported, in the data folder: they
/// cannot be downloaded again, so they are not cache.
const FONTS_FOLDER: &str = "fonts";

/// The folder of the reader's own files, inside `PKGDATADIR`.
const READER_FOLDER: &str = "reader";

/// The folder of the fonts that ship, inside `PKGDATADIR`.
const SHIPPED_FONTS_FOLDER: &str = "fonts";

/// What the folder of the fonts that ship is called where there is no package,
/// beside the folders a test chose: not `fonts`, which is the imported ones.
const TESTED_SHIPPED_FONTS_FOLDER: &str = "shipped-fonts";

/// Where `PKGDATADIR` is when the interface does not say: the place of a
/// package installed in `/usr`.
const SYSTEM_PKGDATADIR: &str = "/usr/share/lectern";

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
    /// The folder of the cache of lookups (TAR-095); like the images, it holds
    /// only what can be fetched again.
    pub lookups: PathBuf,
    /// The folder of the fonts that the owner imported (TAR-093), served as
    /// `lectern://fonts/<file>`. The files are the owner's: nothing here is
    /// deleted without Undo.
    pub fonts: PathBuf,
    /// The reader's own files (`reader/` of the repository, as the package
    /// installs it): the shell, its scripts, foliate-js, the style sheets. Read
    /// only, never written, and served as `lectern://reader/<path>`.
    pub reader: PathBuf,
    /// The fonts that ship (the six families, as upstream's TTF files), served
    /// as `lectern://fonts/<file>` before the imported ones. Read only.
    pub shipped_fonts: PathBuf,
}

impl Paths {
    /// The folders of the user: `lectern/library.sqlite` and `lectern/fonts` in
    /// the data folder, `lectern/images` and `lectern/lookups` in the cache
    /// folder; the reader and the fonts that ship are in `/usr/share/lectern`
    /// until [`with_pkgdatadir`](Self::with_pkgdatadir) says where the package
    /// is. [`FacadeError::Paths`] when the system names no home folder.
    pub fn xdg() -> Result<Self, FacadeError> {
        let dirs = ProjectDirs::from("", "", FOLDER).ok_or(FacadeError::Paths)?;
        Ok(Self::in_folders(dirs.data_dir(), dirs.cache_dir())
            .with_pkgdatadir(Path::new(SYSTEM_PKGDATADIR)))
    }

    /// The same layout under the given data and cache folders. The reader and
    /// the fonts that ship are in folders beside the data folder, which a
    /// test fills or leaves empty.
    pub fn in_folders(data: &Path, cache: &Path) -> Self {
        Self {
            library: LibraryPlace::File(data.join(LIBRARY_FILE)),
            images: cache.join(IMAGES_FOLDER),
            lookups: cache.join(LOOKUPS_FOLDER),
            fonts: data.join(FONTS_FOLDER),
            reader: data.join(READER_FOLDER),
            shipped_fonts: data.join(TESTED_SHIPPED_FONTS_FOLDER),
        }
    }

    /// The same paths, with the reader and the fonts that ship in the folder
    /// `pkgdatadir`, where the package installs them: `<pkgdatadir>/reader`
    /// and `<pkgdatadir>/fonts`. The interface gives its `PKGDATADIR`.
    #[must_use]
    pub fn with_pkgdatadir(self, pkgdatadir: &Path) -> Self {
        Self {
            reader: pkgdatadir.join(READER_FOLDER),
            shipped_fonts: pkgdatadir.join(SHIPPED_FONTS_FOLDER),
            ..self
        }
    }

    /// A library in the file `library` and a cache in the folder `images`. The
    /// fonts go in a folder beside the library, and the lookups in one beside
    /// the images.
    pub fn at(library: impl Into<PathBuf>, images: impl Into<PathBuf>) -> Self {
        let library = library.into();
        let images = images.into();
        Self {
            fonts: beside(&library, FONTS_FOLDER),
            lookups: beside(&images, LOOKUPS_FOLDER),
            reader: beside(&library, READER_FOLDER),
            shipped_fonts: beside(&library, TESTED_SHIPPED_FONTS_FOLDER),
            library: LibraryPlace::File(library),
            images,
        }
    }

    /// A library in memory and a cache in the folder `images`. The fonts and
    /// the lookups go in folders beside the images.
    pub fn in_memory(images: impl Into<PathBuf>) -> Self {
        let images = images.into();
        Self {
            fonts: beside(&images, FONTS_FOLDER),
            lookups: beside(&images, LOOKUPS_FOLDER),
            reader: beside(&images, READER_FOLDER),
            shipped_fonts: beside(&images, TESTED_SHIPPED_FONTS_FOLDER),
            library: LibraryPlace::Memory,
            images,
        }
    }
}

/// A folder named `name` in the folder that holds `path`.
fn beside(path: &Path, name: &str) -> PathBuf {
    path.parent().unwrap_or(path).join(name)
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
                lookups,
                fonts,
                ..
            }) => {
                assert!(file.ends_with("lectern/library.sqlite"), "{file:?}");
                assert!(images.ends_with("lectern/images"), "{images:?}");
                assert!(lookups.ends_with("lectern/lookups"), "{lookups:?}");
                assert!(fonts.ends_with("lectern/fonts"), "{fonts:?}");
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
    fn the_fonts_are_in_the_data_folder_and_the_lookups_in_the_cache() {
        let paths = Paths::in_folders(Path::new("/data/lectern"), Path::new("/cache/lectern"));
        assert_eq!(paths.fonts, PathBuf::from("/data/lectern/fonts"));
        assert_eq!(paths.lookups, PathBuf::from("/cache/lectern/lookups"));
    }

    #[test]
    fn a_test_gets_the_fonts_and_the_lookups_beside_what_it_chose() {
        let file = Paths::at("/tmp/data/a.sqlite", "/tmp/cache/images");
        assert_eq!(file.fonts, PathBuf::from("/tmp/data/fonts"));
        assert_eq!(file.lookups, PathBuf::from("/tmp/cache/lookups"));
        let memory = Paths::in_memory("/tmp/cache/images");
        assert_eq!(memory.fonts, PathBuf::from("/tmp/cache/fonts"));
        assert_eq!(memory.lookups, PathBuf::from("/tmp/cache/lookups"));
    }

    #[test]
    fn the_reader_and_the_fonts_that_ship_are_in_the_folder_of_the_package() {
        let paths =
            Paths::in_memory("/tmp/images").with_pkgdatadir(Path::new("/app/share/lectern"));
        assert_eq!(paths.reader, PathBuf::from("/app/share/lectern/reader"));
        assert_eq!(
            paths.shipped_fonts,
            PathBuf::from("/app/share/lectern/fonts")
        );
        // Nothing else moves.
        assert_eq!(paths.fonts, PathBuf::from("/tmp/fonts"));
        assert_eq!(paths.images, PathBuf::from("/tmp/images"));
        assert_eq!(paths.library, LibraryPlace::Memory);
    }

    #[test]
    fn the_folders_of_the_user_look_for_the_package_in_usr_until_told_where_it_is() {
        if let Ok(paths) = Paths::xdg() {
            assert_eq!(paths.reader, PathBuf::from("/usr/share/lectern/reader"));
            assert_eq!(
                paths.shipped_fonts,
                PathBuf::from("/usr/share/lectern/fonts")
            );
        }
    }

    #[test]
    fn a_test_gets_the_reader_and_the_fonts_that_ship_in_folders_it_can_fill() {
        let paths = Paths::in_folders(Path::new("/data/lectern"), Path::new("/cache/lectern"));
        assert_eq!(paths.reader, PathBuf::from("/data/lectern/reader"));
        assert_eq!(
            paths.shipped_fonts,
            PathBuf::from("/data/lectern/shipped-fonts")
        );
        let file = Paths::at("/tmp/data/a.sqlite", "/tmp/cache/images");
        assert_eq!(file.reader, PathBuf::from("/tmp/data/reader"));
        assert_eq!(file.shipped_fonts, PathBuf::from("/tmp/data/shipped-fonts"));
        let memory = Paths::in_memory("/tmp/cache/images");
        assert_eq!(memory.reader, PathBuf::from("/tmp/cache/reader"));
        assert_eq!(
            memory.shipped_fonts,
            PathBuf::from("/tmp/cache/shipped-fonts")
        );
        // Never the same folder as the imported fonts.
        assert_ne!(memory.shipped_fonts, memory.fonts);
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
