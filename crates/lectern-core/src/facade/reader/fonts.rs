// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The fonts of the reader, in the core: the families of the computer that the
//! person added and the files that they imported. Written by TAR-093
//! (`reader/fonts.rs` has the types and the files; this file copies an imported
//! file into the folder `Paths::fonts` before the transaction, keeps the whole
//! list, in order, in the key `reader.fonts`, puts the text back in the default
//! font when the one in use is removed, in the same transaction, and says what
//! changed). The promises are in
//! [`ReaderDoor`](super::ReaderDoor).

use std::path::PathBuf;

use crate::facade::app::Core;
use crate::facade::task::{Attempt, Task};
use crate::facade::Event;
use crate::instapaper::{ApiConnector, InstapaperApi};
use crate::reader::fonts::{self, FontEntry, RemovedFont};
use crate::reader::settings::FontFamily;
use crate::secrets::SecretStore;

impl<C, S> Core<C, S>
where
    C: ApiConnector + 'static,
    C::Api: InstapaperApi,
    S: SecretStore + 'static,
{
    pub(super) fn reader_fonts(&self) -> Attempt<Vec<FontEntry>> {
        let folder = self.inner.paths.fonts.clone();
        self.read_reader(move |connection| fonts::list(connection, &folder))
    }

    /// The copy is made before the transaction, and the list is changed inside
    /// it: when the transaction fails, the list is as it was.
    pub(super) fn import_font(&self, file: PathBuf) -> Task<FontEntry> {
        let folder = self.inner.paths.fonts.clone();
        let list = folder.clone();
        self.command_reader_prepared(
            move |_now| fonts::copy(&folder, &file),
            move |transaction, _now, copied| fonts::import(transaction, &list, &copied?),
            |core, entry| {
                core.publish(Event::ReaderSettingsChanged);
                entry
            },
        )
    }

    pub(super) fn add_installed_font(&self, family: FontFamily) -> Task<FontEntry> {
        self.command_reader(
            move |transaction, _now| fonts::add_installed(transaction, &family),
            |core, entry| {
                core.publish(Event::ReaderSettingsChanged);
                entry
            },
        )
    }

    /// The fonts of the settings that used it go back to the default in the
    /// same transaction.
    pub(super) fn remove_font(&self, family: FontFamily) -> Task<RemovedFont> {
        let folder = self.inner.paths.fonts.clone();
        self.command_reader(
            move |transaction, _now| fonts::remove(transaction, &folder, &family),
            |core, removed| {
                core.publish(Event::ReaderSettingsChanged);
                removed
            },
        )
    }

    pub(super) fn restore_font(&self, removed: RemovedFont) -> Task<()> {
        self.command_reader(
            move |transaction, _now| fonts::restore(transaction, &removed),
            |core, ()| core.publish(Event::ReaderSettingsChanged),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::fs;
    use std::path::Path;

    use std::sync::Arc;

    use jiff::Timestamp;
    use tokio::runtime::Handle;

    use crate::facade::app::Core;
    use crate::facade::paths::Paths;
    use crate::facade::state::Network;
    use crate::facade::{Event, FacadeError};
    use crate::instapaper::fake::{FakeConnector, FakeInstapaper};
    use crate::library::connection::Library;
    use crate::library::LibraryError;
    use crate::reader::fonts::{FontSource, FontStatus};
    use crate::reader::settings::{FontFamily, TextFont, TEXT_FONT};
    use crate::reader::ReaderError;
    use crate::secrets::MemorySecretStore;

    type TestResult = Result<(), Box<dyn Error>>;

    fn family(name: &str) -> FontFamily {
        FontFamily::new(name).expect("a family")
    }

    /// A core on a library in memory, with its folders in `dir`: the imported
    /// fonts are in `dir/fonts`.
    async fn core(dir: &Path) -> Result<Core<FakeConnector, MemorySecretStore>, Box<dyn Error>> {
        Ok(Core::from_library(
            Library::open_in_memory().await?,
            Paths::in_memory(dir.join("images")),
            Handle::current(),
            FakeInstapaper::new().connector(),
            Arc::new(MemorySecretStore::default()),
            Arc::new(Timestamp::now),
            Network::Offline,
        )
        .await?)
    }

    /// A font that is only good enough to be read: the directory of its tables.
    fn font_bytes() -> Vec<u8> {
        let mut head = vec![0; 54];
        head[12..16].copy_from_slice(&0x5F0F_3CF5_u32.to_be_bytes());
        let mut bytes = vec![0, 1, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0];
        let tables: [(&[u8; 4], Vec<u8>); 3] = [
            (b"cmap", vec![1; 8]),
            (b"glyf", vec![1; 8]),
            (b"head", head),
        ];
        let mut offset = 12 + 16 * 3;
        for (tag, data) in &tables {
            bytes.extend(*tag);
            bytes.extend([0; 4]);
            bytes.extend(u32::try_from(offset).unwrap_or(0).to_be_bytes());
            bytes.extend(u32::try_from(data.len()).unwrap_or(0).to_be_bytes());
            offset += data.len().next_multiple_of(4);
        }
        for (_, data) in tables {
            let padded = data.len().next_multiple_of(4);
            bytes.extend(&data);
            bytes.resize(bytes.len() + padded - data.len(), 0);
        }
        bytes
    }

    fn source(dir: &Path, name: &str) -> Result<std::path::PathBuf, Box<dyn Error>> {
        fs::create_dir_all(dir)?;
        let path = dir.join(name);
        fs::write(&path, font_bytes())?;
        Ok(path)
    }

    #[tokio::test]
    async fn a_family_of_the_computer_is_added_listed_and_told() -> TestResult {
        let dir = tempfile::tempdir()?;
        let core = core(dir.path()).await?;
        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
        assert_eq!(core.reader_fonts().await, Ok(Vec::new()));

        let entry = core.add_installed_font(family("Fira Sans")).await?;
        assert_eq!(entry.source, FontSource::Installed);
        assert_eq!(events.next().await, Some(Event::ReaderSettingsChanged));
        assert_eq!(core.reader_fonts().await, Ok(vec![entry]));
        assert_eq!(
            core.add_installed_font(family("fira sans")).await,
            Err(FacadeError::Reader(ReaderError::FontDuplicate))
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_file_is_imported_into_the_folder_listed_and_told() -> TestResult {
        let dir = tempfile::tempdir()?;
        let core = core(dir.path()).await?;
        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));

        let file = source(&dir.path().join("mine"), "Noto Serif.ttf")?;
        let entry = core.import_font(file).await?;
        assert_eq!(entry.family, family("Noto Serif"));
        let FontSource::File {
            file, path, status, ..
        } = &entry.source
        else {
            panic!("a file")
        };
        assert_eq!(*status, FontStatus::Present);
        assert_eq!(path, &dir.path().join("fonts").join(file.as_str()));
        assert_eq!(fs::read(path)?, font_bytes());
        assert_eq!(events.next().await, Some(Event::ReaderSettingsChanged));
        assert_eq!(core.reader_fonts().await, Ok(vec![entry]));
        Ok(())
    }

    #[tokio::test]
    async fn a_file_that_is_not_a_font_or_is_there_twice_changes_nothing() -> TestResult {
        let dir = tempfile::tempdir()?;
        let core = core(dir.path()).await?;
        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));

        let text = dir.path().join("poem.ttf");
        fs::write(&text, "roses are red")?;
        assert_eq!(
            core.import_font(text).await,
            Err(FacadeError::Reader(ReaderError::Font))
        );
        assert!(!dir.path().join("fonts").exists());

        let file = source(&dir.path().join("mine"), "Noto Serif.ttf")?;
        let entry = core.import_font(file.clone()).await?;
        assert_eq!(events.next().await, Some(Event::ReaderSettingsChanged));
        assert_eq!(
            core.import_font(file).await,
            Err(FacadeError::Reader(ReaderError::FontDuplicate))
        );
        assert_eq!(core.reader_fonts().await, Ok(vec![entry]));
        // Nothing was told but the import: the next command's event is the next.
        core.add_installed_font(family("Fira Sans")).await?;
        assert_eq!(events.next().await, Some(Event::ReaderSettingsChanged));
        Ok(())
    }

    #[tokio::test]
    async fn importing_again_a_font_whose_file_was_missing_brings_it_back_and_tells() -> TestResult
    {
        let dir = tempfile::tempdir()?;
        let core = core(dir.path()).await?;
        let file = source(&dir.path().join("mine"), "Noto Serif.ttf")?;
        let entry = core.import_font(file.clone()).await?;
        let FontSource::File { path, .. } = &entry.source else {
            panic!("a file")
        };
        fs::remove_file(path)?;
        let listed = core.reader_fonts().await?;
        assert!(matches!(
            listed[0].source,
            FontSource::File {
                status: FontStatus::Missing,
                ..
            }
        ));

        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
        let back = core.import_font(file.clone()).await?;
        assert_eq!(back, entry);
        assert_eq!(events.next().await, Some(Event::ReaderSettingsChanged));
        assert_eq!(fs::read(path)?, font_bytes());
        assert_eq!(core.reader_fonts().await?.len(), 1);
        // Now that it is there, the same file is a duplicate.
        assert_eq!(
            core.import_font(file).await,
            Err(FacadeError::Reader(ReaderError::FontDuplicate))
        );
        Ok(())
    }

    #[tokio::test]
    async fn removing_the_font_in_use_puts_the_text_back_and_restoring_brings_both_back(
    ) -> TestResult {
        let dir = tempfile::tempdir()?;
        let core = core(dir.path()).await?;
        let noto = TextFont::Custom(family("Noto Serif"));
        core.import_font(source(&dir.path().join("mine"), "Noto Serif.ttf")?)
            .await?;
        let write = noto.clone();
        core.command(
            move |transaction, _now| TEXT_FONT.write(transaction, &write),
            |_core, ()| (),
        )
        .await?;
        let text_font = || core.read(|connection| TEXT_FONT.read(connection));

        let mut events = core.subscribe();
        assert_eq!(events.next().await, Some(Event::Reload));
        let removed = core.remove_font(family("Noto Serif")).await?;
        assert!(removed.text_font);
        assert_eq!(events.next().await, Some(Event::ReaderSettingsChanged));
        assert_eq!(text_font().await, Ok(TextFont::Literata));
        assert_eq!(core.reader_fonts().await, Ok(Vec::new()));

        core.restore_font(removed).await?;
        assert_eq!(events.next().await, Some(Event::ReaderSettingsChanged));
        assert_eq!(text_font().await, Ok(noto));
        assert_eq!(core.reader_fonts().await?.len(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn removing_a_font_that_is_not_there_is_not_found() -> TestResult {
        let dir = tempfile::tempdir()?;
        let core = core(dir.path()).await?;
        assert_eq!(
            core.remove_font(family("Nothing")).await,
            Err(FacadeError::Library(LibraryError::NotFound))
        );
        Ok(())
    }
}
