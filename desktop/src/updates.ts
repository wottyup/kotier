export type GitHubRelease = {
  tag_name: string
  html_url: string
  draft: boolean
  prerelease: boolean
  assets: { name: string }[]
}

type Version = { major: number; minor: number; patch: number; phase: number; sequence: number }

function parseVersion(value: string): Version | null {
  const match = value.match(new RegExp('(?:^|[-_/])v?([0-9]+)[.]([0-9]+)[.]([0-9]+)(?:-(dev|beta)[.]([0-9]+))?$', 'i'))
  if (!match) return null
  return {
    major: Number(match[1]), minor: Number(match[2]), patch: Number(match[3]),
    phase: match[4] === 'dev' ? 0 : match[4] === 'beta' ? 1 : 2,
    sequence: Number(match[5] ?? 0),
  }
}

function compareVersion(left: Version, right: Version): number {
  for (const key of ['major', 'minor', 'patch', 'phase', 'sequence'] as const) {
    const difference = left[key] - right[key]
    if (difference) return difference
  }
  return 0
}

export function latestDesktopRelease(releases: GitHubRelease[]): { version: string; url: string } | null {
  let latest: { version: string; url: string; parsed: Version } | null = null
  for (const release of releases) {
    if (release.draft) continue
    if (!release.html_url?.startsWith('https://github.com/wottyup/kotier/releases/tag/')) continue
    for (const asset of release.assets ?? []) {
      const match = asset.name.match(/^Kotier_(.+)_x64-setup[.]exe$/i)
      const version = match?.[1]
      const parsed = version ? parseVersion(version) : null
      if (!version || !parsed || (latest && compareVersion(parsed, latest.parsed) <= 0)) continue
      latest = { version: `v${version}`, url: release.html_url, parsed }
    }
  }
  return latest && { version: latest.version, url: latest.url }
}

export function isNewerVersion(candidate: string, current: string): boolean {
  const candidateVersion = parseVersion(candidate)
  const currentVersion = parseVersion(current)
  if (!candidateVersion || !currentVersion) return false
  return compareVersion(candidateVersion, currentVersion) > 0
}
