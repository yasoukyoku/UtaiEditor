// The entry comment does not count.
/* Neither does this one: import "react"; */
import type { Options } from "./types";
import "./tripwire";
import { start } from "./start";

const options: Options = {};
start(options);
