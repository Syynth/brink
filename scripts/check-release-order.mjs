// Checks that release-plz can publish our crates one after the other.
//
// release-plz puts a crate after what it needs to build, and ignores what only
// its tests need. But if a dev-dependency has a version, `cargo publish` wants
// that version to be on crates.io already. So a release can stop halfway, with
// some crates published (0.0.18 did).
//
// A dev-dependency on one of our crates may have a version only if the crate
// also needs it to build, if only through another crate. Otherwise write it as
// `name = { path = "…" }`: cargo leaves that out of what it publishes.

import { execFileSync } from "node:child_process";
import { pathToFileURL } from "node:url";

/** `packages` is that of `cargo metadata`. Returns `[crate, dependency]` pairs. */
export function findOrderProblems(packages) {
  const ours = new Map(packages.filter((p) => p.publish?.length !== 0).map((p) => [p.name, p]));
  const isDev = (d) => d.kind === "dev";

  const neededToBuild = (name, seen = new Set()) => {
    for (const d of ours.get(name).dependencies) {
      if (isDev(d) || !ours.has(d.name) || seen.has(d.name)) continue;
      seen.add(d.name);
      neededToBuild(d.name, seen);
    }
    return seen;
  };

  return [...ours.values()].flatMap((crate) => {
    const before = neededToBuild(crate.name);
    return crate.dependencies
      .filter((d) => isDev(d) && d.req !== "*" && ours.has(d.name) && !before.has(d.name))
      .map((d) => [crate.name, d.name]);
  });
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const args = ["metadata", "--no-deps", "--format-version", "1"];
  const text = execFileSync("cargo", args, { encoding: "utf8", maxBuffer: 2 ** 28, timeout: 60_000 });
  const problems = findOrderProblems(JSON.parse(text).packages);
  for (const [crate, dependency] of problems) {
    console.error(
      `${crate}: the dev-dependency \`${dependency}\` has a version, so the next release would stop at ${crate}. ` +
        `Write it as \`${dependency} = { path = "…" }\` (see scripts/check-release-order.mjs).`,
    );
  }
  if (problems.length > 0) process.exit(1);
  console.log("release-plz can publish the crates in order");
}
