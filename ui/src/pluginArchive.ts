export function archivePluginId(name: string): string | undefined {
  return /^airoom-([a-z][a-z0-9-]{0,47})-\d+\.\d+\.\d+(?:-(?:linux-x86_64|macos-aarch64))?\.tar\.gz$/.exec(name)?.[1];
}
