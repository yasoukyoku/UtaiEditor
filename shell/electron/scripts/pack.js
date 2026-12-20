// SPDX-License-Identifier: GPL-3.0-or-later
// Turns an unpacked Electron into the shell: our code as resources/app.asar, our icon, names and version in the program,
// the hash that binds the program to the archive, and the fuses. The archive also holds native.json, the SHA-256 of the
// Node-API module that tools/dev/electron_package.py has put into FOLDER as resources/utai-pipe.node.
// tools/dev/electron_package.py calls it.
//
//   node scripts/pack.js BUILD FOLDER ICON
import { Buffer } from "node:buffer";
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { Readable } from "node:stream";
import { createPackageFromStreams, getRawHeader } from "@electron/asar";
import { flipFuses, FuseState, FuseV1Options, FuseVersion, getCurrentFuseWire } from "@electron/fuses";
import { Data, NtExecutable, NtExecutableResource, Resource } from "resedit";
import packageFile from "../package.json" with { type: "json" };

const PRODUCT = "UtaiEditor";
const PROGRAM = "utai-ui.exe";
const ARCHIVE = "resources\\app.asar";
const CODE = ["main.cjs", "preload.cjs"];
/** The module in the resources of the program, and the file of the archive that holds its hash. */
const MODULE = "utai-pipe.node";
const NATIVE = "native.json";

/** Every fuse of this version has a value here; flipFuses refuses a version of Electron that has more. */
export const FUSES = {
  // The program must not serve as a plain Node, take code from variables or open a debugger.
  RunAsNode: false,
  EnableNodeOptionsEnvironmentVariable: false,
  EnableNodeCliInspectArguments: false,
  // It runs our archive, unchanged, and nothing else.
  EnableEmbeddedAsarIntegrityValidation: true,
  OnlyLoadAppFromAsar: true,
  // The pages have a scheme of their own.
  GrantFileProtocolExtraPrivileges: false,
  // Not used.
  EnableCookieEncryption: false,
  LoadBrowserProcessSpecificV8Snapshot: false,
  // The default of Electron.
  WasmTrapHandlers: true,
};

/**
 * Writes FOLDER/resources/app.asar from the two scripts of BUILD, with package.json and with native.json, which holds the
 * SHA-256 of FOLDER/resources/utai-pipe.node. Refuses before it writes anything when either is not there. Gives the hash.
 */
export async function writeArchive(build, folder) {
  const found = fs.readdirSync(build).sort();
  if (found.join() !== CODE.join()) throw new Error(`the build holds ${found.join(", ")}, not ${CODE.join(", ")}`);
  const native = path.join(folder, "resources", MODULE);
  if (!fs.statSync(native, { throwIfNoEntry: false })?.isFile()) throw new Error(`the folder has no resources/${MODULE}`);
  const hash = createHash("sha256").update(fs.readFileSync(native)).digest("hex");
  const description = { name: PRODUCT, version: packageFile.version, main: CODE[0] };
  const contents = { "package.json": Buffer.from(JSON.stringify(description)) };
  for (const name of CODE) contents[name] = fs.readFileSync(path.join(build, name));
  contents[NATIVE] = Buffer.from(JSON.stringify({ [MODULE]: hash }));
  await createPackageFromStreams(
    path.join(folder, ARCHIVE),
    Object.entries(contents).map(([name, bytes]) => ({
      type: "file",
      path: name,
      unpacked: false,
      stat: { mode: 0o100644, size: bytes.length },
      streamGenerator: () => Readable.from(bytes),
    })),
  );
  return hash;
}

/** The only element of a list. */
function only(list, what) {
  if (list.length !== 1) throw new Error(`Electron's program has ${list.length} ${what}, not one`);
  return list[0];
}

function describeProgram(program, archive, iconFile) {
  const executable = NtExecutable.from(fs.readFileSync(program));
  const resources = NtExecutableResource.from(executable);
  const { entries } = resources;

  const group = only(Resource.IconGroupEntry.fromEntries(entries), "icons");
  const icon = Data.IconFile.from(fs.readFileSync(iconFile));
  Resource.IconGroupEntry.replaceIconsForResource(
    entries,
    group.id,
    group.lang,
    icon.icons.map(({ data }) => data),
  );

  const info = only(Resource.VersionInfo.fromEntries(entries), "version resources");
  const language = only(info.getAllLanguagesForStringValues(), "languages");
  info.removeAllStringValues(language);
  info.setStringValues(language, {
    FileDescription: PRODUCT,
    InternalName: path.parse(PROGRAM).name,
    OriginalFilename: PROGRAM,
    ProductName: PRODUCT,
  });
  info.setFileVersion(packageFile.version, language.lang);
  info.setProductVersion(packageFile.version, language.lang);
  info.outputToResourceEntries(entries);

  // Electron hashes the header of the archive; the header holds the hashes of the files.
  const value = createHash("sha256").update(getRawHeader(archive).headerString).digest("hex");
  resources.replaceResourceEntryFromString(
    "INTEGRITY",
    "ELECTRONASAR",
    language.lang,
    JSON.stringify([{ file: ARCHIVE, alg: "sha256", value }]),
  );
  resources.outputResource(executable);
  fs.writeFileSync(program, Buffer.from(executable.generate()));
}

/** The fuses of a program by name. */
export async function readFuses(program) {
  const { version, ...wire } = await getCurrentFuseWire(program);
  if (version !== FuseVersion.V1) throw new Error(`the fuses have version ${version}`);
  const values = { [FuseState.ENABLE]: true, [FuseState.DISABLE]: false };
  return Object.fromEntries(Object.entries(wire).map(([index, state]) => [FuseV1Options[index], values[state]]));
}

async function setFuses(program, wanted) {
  const byIndex = Object.entries(wanted).map(([name, value]) => [FuseV1Options[name], value]);
  await flipFuses(program, {
    version: FuseVersion.V1,
    strictlyRequireAllFuses: true,
    ...Object.fromEntries(byIndex),
  });
  const found = await readFuses(program);
  const wrong = Object.keys({ ...wanted, ...found }).filter((name) => found[name] !== wanted[name]);
  if (wrong.length > 0) throw new Error(`these fuses did not take their value: ${wrong.join(", ")}`);
}

async function pack(build, folder, iconFile) {
  const archive = path.join(folder, ARCHIVE);
  const program = path.join(folder, PROGRAM);
  const hash = await writeArchive(build, folder);
  fs.renameSync(path.join(folder, "electron.exe"), program);
  describeProgram(program, archive, iconFile);
  // Last, because writing the resources rebuilds the program.
  await setFuses(program, FUSES);
  console.log(`${NATIVE}: ${MODULE} ${hash}`);
  console.log(`packed: ${PROGRAM} ${packageFile.version} with ${CODE.length} scripts and ${Object.keys(FUSES).length} fuses`);
}

if (import.meta.main) {
  const [build, folder, iconFile, ...rest] = process.argv.slice(2);
  if (iconFile === undefined || rest.length > 0) throw new Error("usage: node scripts/pack.js BUILD FOLDER ICON");
  await pack(path.resolve(build), path.resolve(folder), path.resolve(iconFile));
}
