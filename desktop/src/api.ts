import { invoke } from '@tauri-apps/api/core'
import type { Favorite, Profile, PublicNode, Snapshot } from './model'
import { demoSnapshot } from './model'

export const isDesktop = '__TAURI_INTERNALS__' in window
export type DesktopUpdate = { version: string; sha256: string; size: number }

const key = 'kotier-web-preview'
function preview(): Snapshot {
  try { return JSON.parse(localStorage.getItem(key) || '') as Snapshot }
  catch { return structuredClone(demoSnapshot) }
}
function savePreview(data: Snapshot): Snapshot { localStorage.setItem(key, JSON.stringify(data)); return structuredClone(data) }
const unsupported = () => { throw new Error('浏览器预览用于调整界面；请在 Tauri 开发窗口运行真实组网。') }

export async function windowReady(): Promise<void> { if (isDesktop) await invoke('window_ready') }
export async function localProfiles(): Promise<Profile[]> { return isDesktop ? invoke<Profile[]>('local_profiles') : preview().profiles }
export async function snapshot(): Promise<Snapshot> { return isDesktop ? invoke<Snapshot>('snapshot') : preview() }
export async function probePeers(source: string, targets: string[]): Promise<boolean | null> {
  if (!isDesktop) return null
  return invoke<boolean | null>('probe_peers', { source, targets })
}
export async function newProfile(): Promise<Profile> {
  if (isDesktop) return invoke<Profile>('new_profile')
  return { ...structuredClone(demoSnapshot.profiles[0]), instance_name: crypto.randomUUID(), network_label: '', network_name: '', network_secret: '' }
}
export async function saveProfile(profile: Profile): Promise<void> {
  if (isDesktop) return invoke('save_profile', { profile })
  const data = preview()
  const index = data.profiles.findIndex(entry => entry.instance_name === profile.instance_name)
  if (index >= 0) data.profiles[index] = profile
  else data.profiles.push(profile)
  savePreview(data)
}
export async function deleteProfile(instance: string): Promise<void> {
  if (isDesktop) return invoke('delete_profile', { instance })
  const data = preview(); data.profiles = data.profiles.filter(profile => profile.instance_name !== instance); savePreview(data)
}
export async function importProfile(contents: string): Promise<void> {
  if (isDesktop) return invoke('import_profile', { contents })
  const profile = JSON.parse(contents) as Profile
  if (!profile.network_name) throw new Error('配置缺少网络名称')
  if (!profile.instance_name) profile.instance_name = crypto.randomUUID()
  await saveProfile(profile)
}
export async function startProfile(instance: string): Promise<void> { if (!isDesktop) unsupported(); return invoke('start_profile', { instance }) }
export async function stopProfile(instance: string): Promise<boolean> { if (!isDesktop) unsupported(); return invoke<boolean>('stop_profile', { instance }) }
export async function saveFavorites(favorites: Favorite[]): Promise<void> {
  if (isDesktop) return invoke('save_favorites', { favorites })
  const data = preview(); data.favorites = favorites; savePreview(data)
}
export async function saveDeviceIcons(icons: Record<string, string>): Promise<void> {
  if (isDesktop) return invoke('save_device_icons', { icons })
  const data = preview(); data.device_icons = icons; savePreview(data)
}
export async function startOneClick(mode: 'host' | 'guest', code?: string): Promise<void> { if (!isDesktop) unsupported(); return invoke('start_one_click', { mode, code }) }
export async function stopOneClick(): Promise<void> { if (!isDesktop) unsupported(); return invoke('stop_one_click') }
export async function publicNodes(): Promise<PublicNode[]> { if (!isDesktop) return []; return invoke<PublicNode[]>('public_nodes') }
export async function setAutostart(enabled: boolean): Promise<void> { if (!isDesktop) unsupported(); return invoke('set_autostart', { enabled }) }
export async function setAutoReconnect(enabled: boolean): Promise<void> { if (!isDesktop) unsupported(); return invoke('set_auto_reconnect', { enabled }) }
export async function setServiceMode(enabled: boolean): Promise<void> { if (!isDesktop) unsupported(); return invoke('set_service_mode', { enabled }) }
export async function exitApp(): Promise<void> { if (!isDesktop) unsupported(); return invoke('exit_app') }
export async function openConfigDir(): Promise<void> { if (!isDesktop) unsupported(); return invoke('open_config_dir') }
export async function openProjectSite(): Promise<void> { if (!isDesktop) { window.open('https://k.wotty.app', '_blank', 'noopener'); return }; return invoke('open_project_site') }
export async function openProjectRepository(): Promise<void> { if (!isDesktop) { window.open('https://github.com/wottyup/kotier', '_blank', 'noopener'); return }; return invoke('open_project_repository') }
export async function openCommunityStatus(): Promise<void> { if (!isDesktop) { window.open('https://info.qtet.cn/uptime/easytier', '_blank', 'noopener,noreferrer'); return }; return invoke('open_community_status') }
export async function checkDesktopUpdate(): Promise<DesktopUpdate | null> { if (!isDesktop) unsupported(); return invoke<DesktopUpdate | null>('check_desktop_update') }
export async function downloadDesktopUpdate(version: string): Promise<number> { if (!isDesktop) unsupported(); return invoke<number>('download_desktop_update', { version }) }
export async function installDesktopUpdate(version: string): Promise<void> { if (!isDesktop) unsupported(); return invoke('install_desktop_update', { version }) }
