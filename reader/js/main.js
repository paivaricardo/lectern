// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The entry of the reader. The page has no `<script>`: the app puts a user
// script in its own world that does `import('lectern://reader/js/main.js')`,
// and this is what runs. The transport of WebKitGTK is chosen here and nowhere
// else.

import { start } from './shell.js';
import { createWebkitTransport } from './transport-webkit.js';

start({ transport: createWebkitTransport() }).catch((error) => {
    console.error(`[lectern] the shell did not start: ${error?.name ?? 'Error'}`);
});
