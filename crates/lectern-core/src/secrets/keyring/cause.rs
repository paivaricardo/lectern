// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! Why a call to the keyring failed.
//!
//! The errors of `oo7` carry text that may quote the keyring's file, or a
//! path. Only a [`Cause`] goes on: the contract's error for the caller, and a
//! fixed name for the log.

use std::io;

use oo7::ashpd::{self, desktop::ResponseError, PortalError};
use oo7::dbus::{self, ServiceError};
use oo7::file;
use oo7::zbus::{self, fdo, DBusError};

use crate::secrets::SecretError;

/// Why a call failed, in more detail than the contract's [`SecretError`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Cause {
    /// The keyring is locked, and stayed so.
    Locked,
    /// The user dismissed the prompt, or the system said no.
    Refused,
    /// The system keeps the app from its own keyring file.
    NoPermission,
    /// The desktop has no Secret portal.
    NoPortal,
    /// There is no session bus to connect to.
    NoBus,
    /// Nobody on the bus has the name, and nobody took it in time.
    NoService,
    /// No item of the file opens with the secret. One damaged item, alone in
    /// the file, looks the same to `oo7`.
    WrongSecret,
    /// The file, or an item in it, is not what was written.
    Damaged,
    /// The service took too long to answer.
    Timeout,
    /// Reading, writing or talking to the bus failed.
    InputOutput,
    /// Another store, of this process or another, is writing to the file.
    Busy,
    /// Another process changed the file meanwhile.
    Changed,
    /// What was written is not what should be there: the disk is full, most
    /// likely.
    NotWritten,
    /// The file holds no token now, but the one set aside, which may, could not
    /// be removed.
    NotRemoved,
    /// The value is there, and is not text.
    NotText,
    /// Anything else.
    Other,
}

impl Cause {
    /// The name the log gives it. It is all the log says of a failure.
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Locked => "locked",
            Self::Refused => "refused",
            Self::NoPermission => "no permission on the file",
            Self::NoPortal => "no Secret portal",
            Self::NoBus => "no session bus",
            Self::NoService => "no service",
            Self::WrongSecret => "wrong secret, or one damaged item",
            Self::Damaged => "damaged file",
            Self::Timeout => "timeout",
            Self::InputOutput => "input or output",
            Self::Busy => "another write is under way",
            Self::Changed => "changed by another process",
            Self::NotWritten => "not written whole",
            Self::NotRemoved => "the file set aside stays",
            Self::NotText => "not text",
            Self::Other => "other",
        }
    }

    /// Whether the keyring file itself cannot be read, now or ever. The other
    /// causes may pass, or say nothing of the file.
    pub(super) fn unreadable(self) -> bool {
        match self {
            Self::WrongSecret | Self::Damaged => true,
            Self::Locked
            | Self::Refused
            | Self::NoPermission
            | Self::NoPortal
            | Self::NoBus
            | Self::NoService
            | Self::Timeout
            | Self::InputOutput
            | Self::Busy
            | Self::Changed
            | Self::NotWritten
            | Self::NotRemoved
            | Self::NotText
            | Self::Other => false,
        }
    }

    /// The contract's error for it.
    pub(super) fn error(self) -> SecretError {
        match self {
            Self::Locked => SecretError::Locked,
            Self::Refused | Self::NoPermission => SecretError::Denied,
            Self::NoPortal | Self::NoBus | Self::NoService => SecretError::Unavailable,
            // `WrongSecret` is here because nobody types that secret: the
            // portal's is no longer the one the file was written with, and no
            // prompt would open it.
            Self::WrongSecret
            | Self::Damaged
            | Self::Timeout
            | Self::InputOutput
            | Self::Busy
            | Self::Changed
            | Self::NotWritten
            | Self::NotRemoved
            | Self::NotText
            | Self::Other => SecretError::Failed,
        }
    }
}

// The errors of `oo7` are matched without a wildcard: a new one, in a later
// version, stops the build until it has its place.

impl From<oo7::Error> for Cause {
    fn from(error: oo7::Error) -> Self {
        match error {
            oo7::Error::File(error) => (*error).into(),
            oo7::Error::DBus(error) => error.into(),
        }
    }
}

/// An error of the keyring file, the portal's included.
impl From<file::Error> for Cause {
    fn from(error: file::Error) -> Self {
        match error {
            file::Error::Locked => Self::Locked,
            file::Error::Portal(error) => error.into(),
            file::Error::Io(error) => error.into(),
            file::Error::IncorrectSecret => Self::WrongSecret,
            // `WeakKey` is a file whose own numbers make `oo7` refuse to
            // encrypt: it never writes one so.
            file::Error::FileHeaderMismatch(_)
            | file::Error::VersionMismatch(_)
            | file::Error::NoData
            | file::Error::GVariantDeserialization(_)
            | file::Error::SaltSizeMismatch(..)
            | file::Error::WeakKey(_)
            | file::Error::MacError
            | file::Error::ChecksumMismatch
            | file::Error::HashedAttributeMac(_)
            | file::Error::Utf8(_)
            | file::Error::AlgorithmMismatch(_)
            | file::Error::PartiallyCorruptedKeyring { .. } => Self::Damaged,
            file::Error::TargetFileChanged(_) => Self::Changed,
            file::Error::NoParentDir(_)
            | file::Error::InvalidKeyLength { .. }
            | file::Error::NoDataDir
            | file::Error::InvalidItemIndex(_)
            | file::Error::Crypto(_) => Self::Other,
        }
    }
}

/// An error on the keyring file or its folder.
impl From<io::Error> for Cause {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::PermissionDenied => Self::NoPermission,
            _ => Self::InputOutput,
        }
    }
}

/// An error of the Secret portal, which hands the sandboxed app the password
/// of its keyring file.
impl From<ashpd::Error> for Cause {
    fn from(error: ashpd::Error) -> Self {
        match error {
            ashpd::Error::PortalNotFound(_) => Self::NoPortal,
            // `Other` too: the portal answers it for any error of the keyring
            // behind it, and GNOME's returns one when the user dismisses the
            // prompt.
            ashpd::Error::Response(ResponseError::Cancelled | ResponseError::Other)
            | ashpd::Error::Portal(PortalError::Cancelled(_) | PortalError::NotAllowed(_)) => {
                Self::Refused
            }
            ashpd::Error::Zbus(error) | ashpd::Error::Portal(PortalError::ZBus(error)) => {
                error.into()
            }
            ashpd::Error::IO(_) => Self::InputOutput,
            _ => Self::Other,
        }
    }
}

/// An error of the Secret Service.
impl From<dbus::Error> for Cause {
    fn from(error: dbus::Error) -> Self {
        match error {
            dbus::Error::Service(ServiceError::IsLocked(_)) => Self::Locked,
            dbus::Error::Dismissed => Self::Refused,
            dbus::Error::ZBus(error) | dbus::Error::Service(ServiceError::ZBus(error)) => {
                error.into()
            }
            dbus::Error::IO(_) => Self::InputOutput,
            dbus::Error::Service(ServiceError::NoSession(_) | ServiceError::NoSuchObject(_))
            | dbus::Error::Deleted
            | dbus::Error::NotFound(_)
            | dbus::Error::Crypto(_) => Self::Other,
        }
    }
}

/// An error of D-Bus itself.
impl From<zbus::Error> for Cause {
    fn from(error: zbus::Error) -> Self {
        match error {
            zbus::Error::Connection(..) | zbus::Error::Address(_) => Self::NoBus,
            zbus::Error::InputOutput(error) if error.kind() == io::ErrorKind::TimedOut => {
                Self::Timeout
            }
            zbus::Error::InputOutput(_) => Self::InputOutput,
            zbus::Error::FDO(error) => match *error {
                fdo::Error::AccessDenied(_) => Self::Refused,
                // `TimedOut` is the bus, which gave up waiting for the service
                // to start. An answer that takes too long is below.
                fdo::Error::ServiceUnknown(_)
                | fdo::Error::NameHasNoOwner(_)
                | fdo::Error::TimedOut(_) => Self::NoService,
                fdo::Error::NoReply(_) | fdo::Error::Timeout(_) => Self::Timeout,
                fdo::Error::ZBus(error) => error.into(),
                // The service that should take the name did not start.
                error
                    if error
                        .name()
                        .starts_with("org.freedesktop.DBus.Error.Spawn.") =>
                {
                    Self::NoService
                }
                _ => Self::Other,
            },
            _ => Self::Other,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    /// The errors `oo7` returns for the portal, by way of `ashpd`.
    fn portal(error: ashpd::Error) -> oo7::Error {
        file::Error::Portal(error).into()
    }

    /// An error reply with a name the D-Bus specification defines.
    fn bus(error: fdo::Error) -> zbus::Error {
        zbus::Error::FDO(Box::new(error))
    }

    /// Every way an error of the bus reaches the store: from the Secret
    /// Service, in or out of a service error, and from the portal, the same.
    fn each_way(error: &zbus::Error) -> [oo7::Error; 4] {
        [
            dbus::Error::ZBus(error.clone()).into(),
            dbus::Error::Service(ServiceError::ZBus(error.clone())).into(),
            portal(ashpd::Error::Zbus(error.clone())),
            portal(ashpd::Error::Portal(PortalError::ZBus(error.clone()))),
        ]
    }

    /// A detail, which no cause repeats.
    fn detail() -> String {
        "a detail".to_owned()
    }

    fn assert_all(errors: impl IntoIterator<Item = oo7::Error>, cause: Cause, error: SecretError) {
        for from in errors {
            let message = format!("{from:?}");
            let found = Cause::from(from);
            assert_eq!(found, cause, "{message}");
            assert_eq!(found.error(), error, "{message}");
        }
    }

    #[test]
    fn a_locked_keyring_is_locked() {
        let errors: [oo7::Error; 2] = [
            file::Error::Locked.into(),
            dbus::Error::Service(ServiceError::IsLocked(detail())).into(),
        ];
        assert_all(errors, Cause::Locked, SecretError::Locked);
    }

    #[test]
    fn a_refusal_is_denied() {
        let mut errors: Vec<oo7::Error> = vec![
            dbus::Error::Dismissed.into(),
            portal(ashpd::Error::Response(ResponseError::Cancelled)),
            // GNOME's answer when the user dismisses the portal's prompt.
            portal(ashpd::Error::Response(ResponseError::Other)),
            portal(ashpd::Error::Portal(PortalError::Cancelled(detail()))),
            portal(ashpd::Error::Portal(PortalError::NotAllowed(detail()))),
        ];
        errors.extend(each_way(&bus(fdo::Error::AccessDenied(detail()))));
        assert_all(errors, Cause::Refused, SecretError::Denied);

        let no_permission = io::Error::from(io::ErrorKind::PermissionDenied);
        let error = file::Error::Io(no_permission).into();
        assert_all([error], Cause::NoPermission, SecretError::Denied);
    }

    #[test]
    fn a_system_without_a_keyring_is_unavailable() {
        let secret_portal = "org.freedesktop.portal.Secret".try_into().unwrap();
        let error = portal(ashpd::Error::PortalNotFound(secret_portal));
        assert_all([error], Cause::NoPortal, SecretError::Unavailable);

        let no_bus = io::Error::from(io::ErrorKind::NotFound);
        let address = "unix:path=/nowhere/bus".parse().unwrap();
        for error in [
            zbus::Error::Connection(Arc::new(no_bus), Box::new(address)),
            zbus::Error::Address(detail()),
        ] {
            let errors = each_way(&error);
            assert_all(errors, Cause::NoBus, SecretError::Unavailable);
        }
        for error in [
            bus(fdo::Error::ServiceUnknown(detail())),
            bus(fdo::Error::NameHasNoOwner(detail())),
            bus(fdo::Error::SpawnExecFailed(detail())),
            bus(fdo::Error::SpawnChildExited(detail())),
            bus(fdo::Error::SpawnServiceNotFound(detail())),
            // The bus gave up waiting for the service to start.
            bus(fdo::Error::TimedOut(detail())),
            // `zbus` may wrap one of its errors in another.
            bus(fdo::Error::ZBus(bus(fdo::Error::ServiceUnknown(detail())))),
        ] {
            let errors = each_way(&error);
            assert_all(errors, Cause::NoService, SecretError::Unavailable);
        }
    }

    #[test]
    fn a_file_that_cannot_be_read_is_a_failure() {
        let error = file::Error::IncorrectSecret.into();
        assert_all([error], Cause::WrongSecret, SecretError::Failed);

        let not_utf_8 = vec![0xff];
        let errors: Vec<oo7::Error> = vec![
            file::Error::FileHeaderMismatch(Some(detail())).into(),
            file::Error::VersionMismatch(Some(vec![9, 9])).into(),
            file::Error::NoData.into(),
            file::Error::SaltSizeMismatch(1, 2).into(),
            file::Error::WeakKey(file::WeakKeyError::IterationCountTooLow(1)).into(),
            file::Error::MacError.into(),
            file::Error::ChecksumMismatch.into(),
            file::Error::HashedAttributeMac(detail()).into(),
            file::Error::Utf8(std::str::from_utf8(&not_utf_8).unwrap_err()).into(),
            file::Error::AlgorithmMismatch(1).into(),
            file::Error::PartiallyCorruptedKeyring {
                valid_items: 1,
                broken_items: 2,
            }
            .into(),
        ];
        assert_all(errors, Cause::Damaged, SecretError::Failed);
    }

    #[test]
    fn only_a_file_that_cannot_be_read_is_unreadable() {
        for cause in [Cause::WrongSecret, Cause::Damaged] {
            assert!(cause.unreadable(), "{cause:?}");
        }
        for cause in [
            Cause::Locked,
            Cause::Refused,
            Cause::NoPermission,
            Cause::NoPortal,
            Cause::NoBus,
            Cause::NoService,
            Cause::Timeout,
            Cause::InputOutput,
            Cause::Busy,
            Cause::Changed,
            Cause::NotWritten,
            Cause::NotRemoved,
            Cause::NotText,
            Cause::Other,
        ] {
            assert!(!cause.unreadable(), "{cause:?}");
        }
    }

    #[test]
    fn a_service_that_does_not_answer_in_time_is_a_failure() {
        let late = io::Error::from(io::ErrorKind::TimedOut);
        for error in [
            zbus::Error::InputOutput(Arc::new(late)),
            bus(fdo::Error::NoReply(detail())),
            bus(fdo::Error::Timeout(detail())),
        ] {
            let errors = each_way(&error);
            assert_all(errors, Cause::Timeout, SecretError::Failed);
        }
    }

    #[test]
    fn a_failed_read_or_write_is_a_failure() {
        let mut errors: Vec<oo7::Error> = vec![
            file::Error::Io(io::Error::other("full")).into(),
            portal(ashpd::Error::IO(io::Error::other("closed"))),
            dbus::Error::IO(io::Error::other("the prompt went away")).into(),
        ];
        let closed = zbus::Error::InputOutput(Arc::new(io::Error::other("closed")));
        errors.extend(each_way(&closed));
        assert_all(errors, Cause::InputOutput, SecretError::Failed);
    }

    #[test]
    fn any_other_error_is_a_failure() {
        let error = file::Error::TargetFileChanged(detail()).into();
        assert_all([error], Cause::Changed, SecretError::Failed);

        let mut errors: Vec<oo7::Error> = vec![
            file::Error::NoParentDir(detail()).into(),
            file::Error::InvalidKeyLength {
                expected: 16,
                actual: 1,
            }
            .into(),
            file::Error::NoDataDir.into(),
            file::Error::InvalidItemIndex(1).into(),
            portal(ashpd::Error::NoResponse),
            portal(ashpd::Error::RequiresVersion(2, 1)),
            portal(ashpd::Error::Portal(PortalError::Failed(detail()))),
            dbus::Error::Service(ServiceError::NoSession(detail())).into(),
            dbus::Error::Service(ServiceError::NoSuchObject(detail())).into(),
            dbus::Error::Deleted.into(),
            dbus::Error::NotFound(detail()).into(),
        ];
        for error in [
            zbus::Error::Handshake(detail()),
            zbus::Error::InvalidReply,
            bus(fdo::Error::Failed(detail())),
            bus(fdo::Error::UnknownMethod(detail())),
        ] {
            errors.extend(each_way(&error));
        }
        assert_all(errors, Cause::Other, SecretError::Failed);
        assert_eq!(Cause::Busy.error(), SecretError::Failed);
        assert_eq!(Cause::NotText.error(), SecretError::Failed);
        assert_eq!(Cause::NotWritten.error(), SecretError::Failed);
        assert_eq!(Cause::NotRemoved.error(), SecretError::Failed);
    }
}
