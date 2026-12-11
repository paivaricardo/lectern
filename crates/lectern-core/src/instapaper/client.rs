// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The HTTP transport of the API client: the base URL (the real one or a
//! test server's), the token as `Authorization: Bearer`, JSON both ways,
//! the User-Agent and the timeouts, the retries of a 429 and a 5xx, and the
//! status of an answer turned into an [`ApiError`](super::ApiError); and the
//! [`ApiConnector`](super::ApiConnector) of the real client, which keeps the
//! base URL and the HTTP client and builds a client for each token. The
//! connector needs no API trait of its client, so it compiles while the
//! client implements only [`AccountApi`](super::AccountApi); TAR-046 to
//! TAR-049 add the other four. Written by TAR-039.
