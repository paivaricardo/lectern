// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The session: the client of Instapaper, what is known of its token, and
//! what the core is told about the network. Internal to the core, so
//! `#[doc(hidden)]`: its items are `pub` only because nothing else keeps the
//! compiler from calling them dead until part B uses them.
//!
//! It is one value under one `std::sync::Mutex` of [`Inner`](super::app::Inner)
//! (a leaf: held for a few instructions, never across an `await`). A command
//! that needs the client copies a [`Client`] out and uses the copy, so an
//! account command never waits for a request that is in flight.
//!
//! # The generation
//!
//! Every client that is installed gets the next number. A 401 that comes
//! back is stored with the number of the client that got it
//! ([`Session::refuse`]) and is ignored if that client is not the current one:
//! a late answer to a client that left (the account was disconnected, replaced
//! or connected again meanwhile) must not say that the new token is refused.
//!
//! Written in step 2 of TAR-060 so that the two halves of part B share it;
//! part B's engine (`accounts.rs`, `lifecycle.rs`, `scheduler.rs`) writes to
//! it, and everyone else reads a copy.

use std::sync::Arc;

use super::state::{Network, Token};
use crate::instapaper::types::UserId;

/// A client of Instapaper, with the account it was built for.
///
/// Cheap to clone: the `Api` is shared.
pub struct Client<A> {
    /// The client, built from the token of the keyring.
    pub api: Arc<A>,
    /// The account whose token it holds, as the library reads it.
    pub account: UserId,
    /// The number of this client among those the session installed.
    pub generation: u64,
}

impl<A> Clone for Client<A> {
    fn clone(&self) -> Self {
        Self {
            api: Arc::clone(&self.api),
            account: self.account,
            generation: self.generation,
        }
    }
}

/// The account that the articles belong to, as the core last looked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    NotLooked,
    /// `None`: a library with no articles of an account.
    Of(Option<UserId>),
}

/// The client, the token's state and the network. Whether the core is closing
/// is [`Life`](super::locks::Life)'s.
pub struct Session<A> {
    client: Option<Client<A>>,
    token: Token,
    network: Network,
    generation: u64,
    /// The account whose articles the lists, the list of Undo and the cache
    /// of images were built for.
    owner: Owner,
}

impl<A> Default for Session<A> {
    fn default() -> Self {
        Self {
            client: None,
            token: Token::Checking,
            network: Network::Online,
            generation: 0,
            owner: Owner::NotLooked,
        }
    }
}

impl<A> Session<A> {
    pub fn new() -> Self {
        Self::default()
    }

    /// A copy of the client, if one is installed and its token works (or is
    /// not yet known to be refused).
    pub fn client(&self) -> Option<Client<A>> {
        self.client.clone()
    }

    /// The state of the token, as `Status` says it.
    pub fn token(&self) -> Token {
        self.token.clone()
    }

    pub fn network(&self) -> Network {
        self.network
    }

    /// Sets the network, and says whether it changed.
    pub fn set_network(&mut self, network: Network) -> bool {
        std::mem::replace(&mut self.network, network) != network
    }

    /// Installs the client of `account`, whose token works: the next
    /// generation, and the token is `Working`. Returns a copy of the client.
    pub fn install(&mut self, api: A, account: UserId) -> Client<A> {
        self.generation += 1;
        let client = Client {
            api: Arc::new(api),
            account,
            generation: self.generation,
        };
        self.client = Some(client.clone());
        self.token = Token::Working;
        client
    }

    /// There is no client: the account was disconnected, or its token is not
    /// in the keyring. `token` says why, when it is not the end of an
    /// account.
    pub fn remove(&mut self, token: Token) {
        self.generation += 1;
        self.client = None;
        self.token = token;
    }

    /// Instapaper refused the token of the client of `generation`. Ignored,
    /// and `false`, if that client is not the current one: it left before the
    /// answer came. Otherwise the token is `Refused` and the client stays, so
    /// that the keyring is not asked again; the next `connect` replaces it.
    pub fn refuse(&mut self, generation: u64) -> bool {
        match &self.client {
            Some(client) if client.generation == generation => {
                self.token = Token::Refused;
                true
            }
            _ => false,
        }
    }

    /// Says which account the synced articles of the library belong to now,
    /// and whether that is **another** than the one the core had last looked
    /// at, whose articles are on the screens. The first look is no change, and
    /// neither is the first account that a library without one gets: there is
    /// nothing of an old account to take away.
    pub fn set_owner(&mut self, owner: Option<UserId>) -> bool {
        let changed = matches!(self.owner, Owner::Of(Some(before)) if Some(before) != owner);
        self.owner = Owner::Of(owner);
        changed
    }

    /// The token could not be read from the keyring.
    pub fn unreadable(&mut self, error: crate::secrets::SecretError) {
        self.token = Token::Unreadable(error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::SecretError;

    #[test]
    fn a_new_session_has_no_client_and_a_token_nobody_has_checked() {
        let session = Session::<u8>::new();
        assert!(session.client().is_none());
        assert_eq!(session.token(), Token::Checking);
        assert_eq!(session.network(), Network::Online);
    }

    #[test]
    fn every_client_that_is_installed_has_its_own_generation() {
        let mut session = Session::new();
        let first = session.install(1_u8, UserId(7));
        let second = session.install(2_u8, UserId(7));
        assert!(second.generation > first.generation);
        assert_eq!(session.token(), Token::Working);
        assert_eq!(session.client().map(|client| *client.api), Some(2));
        // Removing counts too: a client that comes back is a new one.
        session.remove(Token::Checking);
        let third = session.install(3_u8, UserId(7));
        assert!(third.generation > second.generation + 1);
    }

    #[test]
    fn a_refusal_of_a_client_that_left_is_ignored() {
        let mut session = Session::new();
        let old = session.install(1_u8, UserId(1));
        let new = session.install(2_u8, UserId(1));
        assert!(!session.refuse(old.generation), "the old client's 401");
        assert_eq!(session.token(), Token::Working);
        assert!(session.refuse(new.generation));
        assert_eq!(session.token(), Token::Refused);
        // The client stays, so the keyring is not asked again.
        assert!(session.client().is_some());
        // A refusal that comes when there is no client is nobody's.
        session.remove(Token::Working);
        assert!(!session.refuse(new.generation));
    }

    #[test]
    fn removing_the_client_says_why() {
        let mut session = Session::new();
        session.install(1_u8, UserId(1));
        session.remove(Token::Refused);
        assert!(session.client().is_none());
        assert_eq!(session.token(), Token::Refused);
        session.unreadable(SecretError::Locked);
        assert_eq!(session.token(), Token::Unreadable(SecretError::Locked));
    }

    #[test]
    fn another_owner_of_the_articles_is_a_change_and_the_first_look_is_not() {
        let mut session = Session::<u8>::new();
        assert!(!session.set_owner(Some(UserId(1))), "the first look");
        assert!(!session.set_owner(Some(UserId(1))));
        assert!(session.set_owner(Some(UserId(2))));
        assert!(!session.set_owner(Some(UserId(2))));
        // The first account of a library that had none takes nothing away.
        let mut fresh = Session::<u8>::new();
        assert!(!fresh.set_owner(None));
        assert!(!fresh.set_owner(Some(UserId(5))));
        assert!(fresh.set_owner(Some(UserId(6))));
    }

    #[test]
    fn the_network_says_whether_it_changed() {
        let mut session = Session::<u8>::new();
        assert!(!session.set_network(Network::Online));
        assert!(session.set_network(Network::Offline));
        assert_eq!(session.network(), Network::Offline);
        assert!(session.set_network(Network::Online));
    }
}
