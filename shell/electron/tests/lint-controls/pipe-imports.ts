// SPDX-License-Identifier: GPL-3.0-or-later
// The tests with real pipes lie one folder below the unit tests, so our files that import Electron are two folders up.
// From this folder the same paths lead to the same files.
import "../../src/main/messages.ts"; // @expect electron
import "../../src/preload.ts"; // @expect electron
