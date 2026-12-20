// SPDX-License-Identifier: GPL-3.0-or-later
// The part of pack.js that the unit tests use. The type check of the tests reads no JavaScript, so without this file it
// would refuse the import.

/**
 * Writes FOLDER/resources/app.asar from the two scripts of BUILD, with package.json and with native.json, which holds the
 * SHA-256 of FOLDER/resources/utai-pipe.node. Refuses before it writes anything when either is not there. Gives the hash.
 */
export function writeArchive(build: string, folder: string): Promise<string>;
