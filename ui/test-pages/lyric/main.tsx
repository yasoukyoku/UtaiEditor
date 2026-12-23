// SPDX-License-Identifier: GPL-3.0-or-later
// Entry of the lyric test page. A test puts its build in the place of the UI's own pages; the shell does not know it.
import "../../src/tripwire";
import { commitsLyric } from "../../src/lyric/commitsLyric.ts";
import { mountLyric } from "./mountLyric";

mountLyric(commitsLyric);
