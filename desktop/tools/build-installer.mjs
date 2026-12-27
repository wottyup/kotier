import { createHash } from 'node:crypto'
import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { run } from '@tauri-apps/cli'

const desktop = fileURLToPath(new URL('../', import.meta.url))
const { version } = JSON.parse(readFileSync(join(desktop, 'package.json'), 'utf8'))
const filename = 'Kotier_' + version + '_x64-setup.exe'
const target = resolve(desktop, process.env.CARGO_TARGET_DIR || 'src-tauri/target')
const bundle = join(target, 'release', 'bundle', 'nsis', filename)

function downloads() {
  // Honor a redirected Downloads folder rather than assuming a drive or account.
  try {
    const path = execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command',
      "[Console]::OutputEncoding = [Text.Encoding]::UTF8; " +
      "[Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\User Shell Folders', '{374DE290-123F-4565-9164-39C4925E467B}', '')",
    ], { encoding: 'utf8', windowsHide: true }).trim()
    if (path) return path
  } catch { /* The per-user default also works without PowerShell. */ }
  return join(homedir(), 'Downloads')
}

function saveInstaller(source, directory) {
  const stamp = new Date().toISOString().replace(/[-:.]/g, '')
  const output = join(directory, filename.replace('.exe', '-' + stamp + '.exe'))
  mkdirSync(directory, { recursive: true })
  // Create a fresh file: copying the original security descriptor can carry
  // the workspace's Low mandatory label into the local installer.
  const data = readFileSync(source)
  writeFileSync(output, data, { flag: 'wx' })
  const digest = bytes => createHash('sha256').update(bytes).digest('hex')
  if (digest(readFileSync(output)) !== digest(data)) throw new Error('安装包副本校验失败：' + output)
  return output
}

const args = process.argv.slice(2)
const exportOnly = args.length === 1 && args[0] === '--export-only'
// Only a default local Windows build has the fixed release path above. Never
// export an older bundle after a debug, cross-target or --no-bundle build.
const local = process.platform === 'win32' && !process.env.CI && args.every(arg => arg === '--verbose' || arg === '-v')
if (!exportOnly) {
  if (local && existsSync(bundle)) {
    const archive = saveInstaller(bundle, resolve(desktop, '../releases'))
    console.log('已归档上一次构建：' + archive)
  }
  await run(['build', ...args], 'tauri')
}
if (local || exportOnly) {
  const output = saveInstaller(bundle, downloads())
  console.log('本机安装请运行：' + output)
}
