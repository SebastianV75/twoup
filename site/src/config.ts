export const repo = "https://github.com/SebastianV75/twoup";

/**
 * The published release, or `null` while there is none. The main button and the install section
 * follow it: change the version after publishing a new release.
 */
export const release: { version: string } | null = { version: "0.3.0" } as { version: string } | null;

/** The files that scripts/package.sh builds. */
export function downloads(version: string) {
  const at = `${repo}/releases/download/v${version}`;
  return {
    linux: `${at}/twoup-${version}-linux-x86_64.tar.gz`,
    macos: `${at}/twoup-${version}-macos-universal.dmg`,
  };
}

export const title = "Twoup: see what your agents changed";
export const description =
  "A native review inbox for pull requests written by coding agents. Compare before and after, then approve or ask for changes. For Linux and macOS, open source.";

/** For search engines. */
export const structured = {
  "@context": "https://schema.org",
  "@type": "SoftwareSourceCode",
  name: "Twoup",
  description,
  codeRepository: repo,
  programmingLanguage: "Rust",
  runtimePlatform: ["Linux", "macOS"],
  license: "https://opensource.org/license/mit",
};
