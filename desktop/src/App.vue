<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, shallowRef, toRaw, watch } from 'vue'
import {
  ArrowUpRight, Check, CircleAlert, Clipboard, Copy, Download, Ellipsis, FileDown, FileUp,
  FolderOpen, Globe, Info, LogOut, Monitor, Moon, Network, Pencil, Pin, Plus, Power, Radio,
  RefreshCw, RotateCcw, Server, Share2, Star, Sun, Trash2, Users, Wifi, X,
} from '@lucide/vue'
import DeviceList from './components/DeviceList.vue'
import TrafficOverview from './components/TrafficOverview.vue'
import ToggleSwitch from './components/ToggleSwitch.vue'
import * as api from './api'
import { devices, type Favorite, type Profile, type PublicNode, type Snapshot } from './model'
import StyledSelect, { type SelectOption } from './components/StyledSelect.vue'
import DeviceIcon from './components/DeviceIcon.vue'
import CurveSidebar from './components/CurveSidebar.vue'
import packageInfo from '../package.json'

type Page = 'network' | 'online' | 'server' | 'settings'
type EditTab = 'basic' | 'route' | 'advanced'
const pages: { id: Page; name: string; icon: string }[] = [
  { id: 'network', name: '网络', icon: '/nav-network.png' },
  { id: 'online', name: '联机', icon: '/nav-online.png' },
  { id: 'server', name: '服务器', icon: '/nav-server.png' },
  { id: 'settings', name: '设置', icon: '/nav-setup.png' },
]
const page = ref<Page>('network')
const sidebarItems = pages.map(item => ({ id: item.id, title: item.name }))
const data = shallowRef<Snapshot | null>(null)
const initialProfiles = shallowRef<Profile[]>([])
const busy = ref('')
const message = ref('')
const messageError = ref(false)
const selectedProfile = ref('')
const publicList = ref<PublicNode[]>([])
const publicLoading = ref(false)
const publicError = ref('')
const favoriteName = ref('')
const favoriteUrl = ref('')
const guestCode = ref('')
const onlineMode = ref<'host' | 'guest'>('host')
const linkMessage = ref('')
const linkMessageError = ref(false)
const selectedPublicId = ref<number | null>(null)
const selectedFavoriteUrl = ref('')
const favoriteEditorOpen = ref(false)
const deviceIconTarget = ref<{ key: string; hostname: string } | null>(null)
const deviceIconOptions = [
  { type: 'wifi', label: 'WiFi' }, { type: 'phone', label: '手机' },
  { type: 'desktop', label: '台式机' }, { type: 'laptop', label: '笔记本' },
  { type: 'server', label: '服务器' }, { type: 'nas', label: 'NAS' },
]
const profileMenuOpen = ref('')
const editorOpen = ref(false)
const editTab = ref<EditTab>('basic')
const draft = ref<Profile | null>(null)
const lines = ref<Record<string, string>>({})
const listenPort = ref('')
const listenPortChanged = ref(false)
const copySource = ref('')
const chooseServers = ref(false)
const showSecret = ref(false)
const updateChecking = ref(false)
const updateStatus = ref('从 GitHub 获取 Windows 版本更新。')
const updateInfo = ref<api.DesktopUpdate | null>(null)
const updateDownloaded = ref(false)
const updateDownloading = ref(false)
const updateInstalling = ref(false)
const importInput = ref<HTMLInputElement | null>(null)
const traffic = ref<Record<string, { down: number; up: number }>>({})
const snapshotStale = ref(false)
const helperExited = ref(false)
const peerReachability = ref<Record<string, boolean>>({})
const healthFailures = new Map<string, number>()
const lastTunRxAt = new Map<string, number>()
const probeOffsets = new Map<string, number>()
let timer: ReturnType<typeof setInterval> | undefined
let healthTimer: ReturnType<typeof setInterval> | undefined
let startupTimer: ReturnType<typeof setInterval> | undefined
let startupRefreshUntil = 0
let noticeTimer: ReturnType<typeof setTimeout> | undefined
let polling = false
let healthPolling = false
let changingNetwork = false
let refreshPending = false
let snapshotGeneration = 0
const pendingInstance = ref('')
let lastSnapshotAt = 0
let lastSnapshotErrorAt = 0
let lastHealthErrorAt = 0
const lastSample = new Map<string, number>()
const sampleByPeer = new Map<string, { rx: number; tx: number }>()
const shownErrors = new Map<string, string>()
const oneClickInstance = 'QtET-OneClick'
const appVersion = packageInfo.version
const themeStorageKey = 'kotier-desktop-theme'
const darkMode = ref(localStorage.getItem(themeStorageKey) === 'dark')
document.documentElement.dataset.theme = darkMode.value ? 'dark' : 'light'
const profiles = computed(() => data.value?.profiles ?? initialProfiles.value)
const favorites = computed(() => data.value?.favorites ?? [])
const runtime = computed(() => data.value?.runtime ?? {})
const runningCount = computed(() => Object.keys(runtime.value).length)
const oneClickRunning = computed(() => Boolean(runtime.value[oneClickInstance]))
const canStart = computed(() => !!data.value && !snapshotStale.value)
const deviceLists = computed(() => Object.fromEntries(Object.entries(runtime.value).map(([name, info]) => [name, devices(info)])))
const oneClickCode = computed(() => data.value?.one_click)
const currentProfile = computed(() => profiles.value.find(profile => profile.instance_name === selectedProfile.value))
const allDevices = computed(() => Object.entries(deviceLists.value).flatMap(([instance, list]) =>
  list.map(device => ({ ...device, instance, network: profiles.value.find(profile => profile.instance_name === instance)?.network_label ||
    profiles.value.find(profile => profile.instance_name === instance)?.network_name || (instance === 'QtET-OneClick' ? '联机房间' : instance) }))))
const selectedDevices = computed(() => deviceLists.value[selectedProfile.value] ?? [])
const visibleDevices = computed(() => snapshotStale.value ? [] :
  selectedDevices.value.map(device => ({ ...device, instance: selectedProfile.value })))
const roomDevices = computed(() => deviceLists.value[oneClickInstance] ?? [])
const roomLocalIp = computed(() => roomDevices.value.find(device => device.local)?.ip || '--')
const roomHostIp = computed(() => roomDevices.value.find(device => !device.local && device.hostname.toLowerCase() === 'host')?.ip || '--')
const roomPeerCount = computed(() => roomDevices.value.filter(device => !device.local && device.connection !== 'server').length)
const roomRuntimeError = computed(() => runtime.value[oneClickInstance]?.error_msg || '')
const localDevice = computed(() => selectedDevices.value.find(device => device.local))
const aggregateTraffic = computed(() => Object.values(traffic.value).reduce((total, sample) => ({ down: total.down + sample.down, up: total.up + sample.up }), { down: 0, up: 0 }))
const aggregateLatency = computed(() => snapshotStale.value ? 0 : allDevices.value.reduce((best, device) =>
  device.latency > 0 && (!best || device.latency < best) ? device.latency : best, 0))
const directAddress = computed(() => {
  if (localDevice.value?.ip && localDevice.value.ip !== '--') return localDevice.value.ip
  const profile = currentProfile.value
  if (profile && !runtime.value[profile.instance_name] && !profile.dhcp) return String(profile.ipv4 || '').split('/')[0] || '--'
  return '--'
})
const directHostname = computed(() => localDevice.value?.hostname || currentProfile.value?.hostname || '')
const directIpModeText = computed(() => currentProfile.value?.dhcp === false ? '恢复 DHCP' : '固定此 IP')
const directActionsEnabled = computed(() => Boolean(canStart.value && currentProfile.value && directAddress.value !== '--' && !busy.value))
const communityStatusUrl = 'https://info.qtet.cn/uptime/easytier'
const selectedPage = computed(() => pages.find(item => item.id === page.value)!)
const selectedPublicNode = computed(() => publicList.value.find(item => item.id === selectedPublicId.value))
const selectedFavorite = computed(() => favorites.value.find(item => item.url === selectedFavoriteUrl.value))
const sourceTab = ref<'community' | 'favorites'>('community')
const pickedServer = computed(() => {
  if (sourceTab.value === 'favorites') return selectedFavorite.value
  return publicError.value || publicLoading.value ? undefined : selectedPublicNode.value
})
const addressHint = computed(() => {
  if (snapshotStale.value) return '本机地址待确认'
  if (!data.value) return '正在读取本机网络…'
  if (!currentProfile.value) return '请先添加或选择一个网络'
  if (!runtime.value[selectedProfile.value]) return '连接后显示本机虚拟 IP'
  if (runtime.value[selectedProfile.value]?.error_msg) return '连接异常，暂未获取地址'
  return '正在获取虚拟 IP…'
})
const devicesHint = computed(() => {
  if (snapshotStale.value) return '正在重新获取设备状态…'
  if (!data.value) return '正在读取设备状态…'
  const name = selectedProfile.value
  if (pendingInstance.value === name) return stateOf(name) + '…'
  if (!runtime.value[name]) return '连接网络后，这里会显示同一内网的设备'
  if (runtime.value[name]?.error_msg) return '请检查上方的网络连接提示'
  return '正在发现内网设备…'
})
const hostCode = computed(() => oneClickRunning.value && !snapshotStale.value && oneClickCode.value?.mode === 'host' ? oneClickCode.value.code : '')
const roomAction = computed(() => onlineMode.value === 'host'
  ? (oneClickRunning.value ? '关闭房间' : '创建房间')
  : (oneClickRunning.value ? '离开房间' : '加入房间'))
const roomDisabled = computed(() => {
  if (busy.value) return true
  if (oneClickRunning.value) return oneClickCode.value?.mode !== onlineMode.value
  return !canStart.value || !!runningCount.value || (onlineMode.value === 'guest' && !guestCode.value.trim())
})
function toggleRoom() {
  if (roomDisabled.value) return
  return performRoom(roomAction.value, () => oneClickRunning.value ? api.stopOneClick() :
    onlineMode.value === 'host' ? api.startOneClick('host') : api.startOneClick('guest', guestCode.value.trim()))
}
// Keep keyboard navigation inside the current dialog and return to its trigger on close.
const iconDialog = ref<HTMLElement | null>(null)
const profileDialog = ref<HTMLElement | null>(null)
let dialogTrigger: HTMLElement | null = null
watch(() => editorOpen.value || !!deviceIconTarget.value, async open => {
  if (open && document.activeElement instanceof HTMLElement) dialogTrigger = document.activeElement
  await nextTick()
  if (open) {
    const dialog = iconDialog.value ?? profileDialog.value
    dialog?.focus()
  } else {
    dialogTrigger?.focus({ preventScroll: true })
    dialogTrigger = null
  }
})
function dismissOverlay(event: KeyboardEvent) {
  if (event.defaultPrevented) return
  if (deviceIconTarget.value) deviceIconTarget.value = null
  else if (editorOpen.value) editorOpen.value = false
  else profileMenuOpen.value = ''
}
const roomStatusText = computed(() => {
  if (roomRuntimeError.value) return networkError(roomRuntimeError.value)
  if (busy.value === '创建房间') return '正在启动房间…'
  if (busy.value === '加入房间') return '正在连接房间节点…'
  if (busy.value === '关闭房间' || busy.value === '离开房间') return '正在断开连接…'
  if (!oneClickRunning.value) return onlineMode.value === 'host' ? '等待创建房间' : '尚未加入联机房间'
  if (!runtime.value[oneClickInstance]?.running) return '正在启动房间…'
  if (runtime.value[oneClickInstance].tun_ready === false) return '网卡未就绪'
  if (onlineMode.value === 'host') return '房间运行中'
  if (roomLocalIp.value === '--') return '已连接房间网络，正在获取虚拟 IP…'
  if (roomHostIp.value === '--') return '已连接房间网络，正在等待房主节点…'
  return '已成功加入联机房间'
})
const selectableServers = computed(() => {
  const options = new Map<string, string>()
  favorites.value.forEach(item => options.set(item.url, item.name || item.url))
  publicList.value.forEach(item => options.set(item.url, item.description || item.url))
  return [...options].map(([url, name]) => ({ url, name }))
})
const profileOptions = computed<SelectOption[]>(() => [{ value: '', label: '选择网络配置' }, ...profiles.value.map(profile => ({ value: profile.instance_name, label: profileName(profile) }))])
const protocolOptions: SelectOption[] = ['', 'udp', 'tcp', 'wg', 'ws', 'wss'].map(value => ({ value, label: value || '默认' }))
const encryptionOptions: SelectOption[] = ['aes-gcm', 'xor', 'chacha20', 'aes-gcm-256', 'openssl-aes128-gcm', 'openssl-aes256-gcm', 'openssl-chacha20'].map(value => ({ value, label: value }))
const protocolSelection = computed({
  get: () => String(draft.value?.default_protocol ?? ''),
  set: (value: string) => { if (draft.value) draft.value.default_protocol = value },
})
const encryptionSelection = computed({
  get: () => String(draft.value?.encryption_algorithm ?? 'aes-gcm'),
  set: (value: string) => { if (draft.value) draft.value.encryption_algorithm = value },
})

const generalFlags = [
  ['latency_first', '低延迟优先'], ['private_mode', '私有模式'], ['enable_encryption', '启用加密'],
  ['enable_ipv6', '启用 IPv6'], ['no_tun', '无 TUN 模式'], ['use_smoltcp', '使用 smoltcp'],
  ['enable_kcp_proxy', '启用 KCP 代理'], ['disable_kcp_input', '禁用 KCP 输入'],
  ['enable_quic_proxy', '启用 QUIC 代理'], ['disable_quic_input', '禁用 QUIC 输入'],
  ['disable_relay_kcp', '禁用 KCP 中继'], ['disable_relay_quic', '禁用 QUIC 中继'],
  ['enable_relay_foreign_network_kcp', 'KCP 转发其他网络'],
  ['enable_relay_foreign_network_quic', 'QUIC 转发其他网络'],
  ['enable_udp_broadcast_relay', 'UDP 广播中继'], ['bind_device', '绑定当前设备'],
  ['multi_thread', '多线程运行'], ['system_forwarding', '系统转发'],
] as const
const p2pFlags = [
  ['disable_p2p', '禁用 P2P'], ['need_p2p', '强制 P2P'], ['lazy_p2p', '延迟建立 P2P'],
  ['p2p_only', '仅 P2P'], ['disable_udp_hole_punching', '禁用 UDP 打洞'],
  ['disable_tcp_hole_punching', '禁用 TCP 打洞'], ['disable_sym_hole_punching', '禁用对称 NAT 打洞'],
  ['disable_upnp', '禁用 UPnP'], ['enable_exit_node', '启用退出节点'],
  ['accept_dns', '接收魔法 DNS'], ['relay_all_peer_rpc', '转发所有 Peer RPC'],
] as const
const lineKeys = ['servers', 'listen_addresses', 'custom_routes', 'exit_nodes', 'proxy_networks', 'foreign_network_whitelist']

function notify(value: string, error = false) {
  message.value = value
  messageError.value = error
  if (noticeTimer) clearTimeout(noticeTimer)
  noticeTimer = setTimeout(() => { message.value = '' }, 4500)
}
function errorText(error: unknown) { return error instanceof Error ? error.message : String(error) }
function listenerPortHint(error: string): string | null {
  if (!/required listener failed to start|failed to listen on/i.test(error) || !/os error (?:10013|10048)(?![0-9])/i.test(error)) return null
  const port = error.match(/(?:tcp|udp):[/][/][^ :]+:([0-9]{1,5})/i)?.[1]
  return (port ? '本机监听端口 ' + port : '本机监听端口') + ' 无法使用（可能被 Windows 保留或被其他程序占用）。请到网络配置修改“本机监听端口”，保存后重新运行网络。'
}
function clearHealth(instance: string) {
  healthFailures.delete(instance)
  probeOffsets.delete(instance)
  delete peerReachability.value[instance]
}
function resetSamples(instance: string) {
  clearHealth(instance)
  lastTunRxAt.delete(instance)
  lastSample.delete(instance)
  shownErrors.delete(instance)
  delete traffic.value[instance]
  for (const key of sampleByPeer.keys()) if (key.startsWith(instance + ':')) sampleByPeer.delete(key)
}
function beginChange(instance: string) {
  changingNetwork = true
  pendingInstance.value = instance
  snapshotGeneration++
}
function finishChange() {
  changingNetwork = false
  pendingInstance.value = ''
  busy.value = ''
  // A snapshot taken before this action cannot acknowledge the new state.
  if (polling) refreshPending = true
  else void refresh()
}
function stopped(instance: string, all: boolean) {
  if (!data.value) return
  const next = { ...data.value.runtime }
  for (const name of all ? Object.keys(next) : [instance]) {
    resetSamples(name)
    delete next[name]
  }
  data.value = { ...data.value, runtime: next, one_click: all || instance === oneClickInstance ? null : data.value.one_click, resume_error: null }
  helperExited.value = false
  if (!Object.keys(next).length) snapshotStale.value = false
}
function switchOn(instance: string) {
  return pendingInstance.value === instance ? busy.value === '启动网络' : !!runtime.value[instance]
}
async function toggleNetwork(instance: string) {
  if (busy.value || !data.value) return
  const stopping = !!runtime.value[instance]
  if (!stopping && !canStart.value) return
  busy.value = stopping ? '停止网络' : '启动网络'
  beginChange(instance)
  selectedProfile.value = instance
  try {
    if (stopping) {
      const all = await api.stopProfile(instance)
      stopped(instance, all)
      notify('网络已断开')
    } else {
      await api.startProfile(instance)
      resetSamples(instance)
      data.value = { ...data.value, runtime: { ...data.value.runtime, [instance]: { running: false } }, resume_error: null }
      beginStartupRefresh()
    }
  } catch (error) {
    const detail = errorText(error)
    notify(networkError(detail), true)
  } finally { finishChange() }
}
function networkError(detail: string) {
  const hint = listenerPortHint(detail)
  if (hint) return hint
  if (/network_secret|password|private_key|secret_key|BEGIN PRIVATE KEY/i.test(detail)) return '网络配置无法加载，请检查网络名称、密钥和高级设置。'
  return detail.split(/\r?\n/)[0].slice(0, 240)
}
async function perform(label: string, action: () => Promise<unknown>) {
  if (busy.value) return
  busy.value = label
  try {
    await action()
    snapshotGeneration++
    if (polling) refreshPending = true
    else void refresh()
    notify(label + '成功')
  } catch (error) { notify(networkError(errorText(error)), true) }
  finally { busy.value = '' }
}

function beginStartupRefresh() {
  startupRefreshUntil = Date.now() + 5000
  if (startupTimer) return
  startupTimer = setInterval(() => {
    if (Date.now() >= startupRefreshUntil) {
      clearInterval(startupTimer)
      startupTimer = undefined
      return
    }
    void refresh()
  }, 350)
}
async function refresh() {
  if (polling || changingNetwork) return
  polling = true
  refreshPending = false
  const generation = snapshotGeneration
  try {
    const next = await api.snapshot()
    if (changingNetwork || generation !== snapshotGeneration) return
    const now = Date.now()
    lastSnapshotAt = now
    snapshotStale.value = !!next.service?.error
    helperExited.value = false
    if (snapshotStale.value) {
      // Keep the last known switch available for stopping, but never infer a
      // live connection from a service's list of desired configurations.
      if (next.service?.running && data.value) {
        next.runtime = { ...data.value.runtime, ...next.runtime }
        next.one_click = data.value.one_click
      }
      data.value = next
      return
    }
    const previousRuntime = runtime.value
    for (const name of Object.keys(previousRuntime)) if (!next.runtime[name]) resetSamples(name)
    if (next.one_click && !next.runtime[oneClickInstance]) next.one_click = null
    if (next.one_click) {
      onlineMode.value = next.one_click.mode
      if (!linkMessageError.value && next.runtime[oneClickInstance]?.running) linkMessage.value = next.one_click.mode === 'host' ? '房间已启动，请将联机码发送给好友。' : ''
    }
    data.value = next
    if (initialProfiles.value.length) initialProfiles.value = []
    const nextTraffic: Record<string, { down: number; up: number }> = {}
    const currentPeers = new Map<string, { rx: number; tx: number }>()
    for (const [instance, info] of Object.entries(next.runtime)) {
      const prior = previousRuntime[instance]?.tun_rx_bytes
      if (!info.running || info.error_msg || info.tun_ready === false) {
        clearHealth(instance)
        lastTunRxAt.delete(instance)
      } else if (prior != null && info.tun_rx_bytes != null && info.tun_rx_bytes > prior) {
        lastTunRxAt.set(instance, now)
        clearHealth(instance)
      }
      const list = deviceLists.value[instance].filter(device => !device.local)
      let rx = 0
      let tx = 0
      for (const device of list) {
        const key = instance + ':' + device.id
        const previousPeer = sampleByPeer.get(key)
        if (previousPeer) {
          rx += Math.max(0, device.rx - previousPeer.rx)
          tx += Math.max(0, device.tx - previousPeer.tx)
        }
        currentPeers.set(key, { rx: device.rx, tx: device.tx })
      }
      const previous = lastSample.get(instance)
      const seconds = previous ? (now - previous) / 1000 : 0
      nextTraffic[instance] = {
        down: previous && seconds > 0 ? rx / seconds : 0,
        up: previous && seconds > 0 ? tx / seconds : 0,
      }
      lastSample.set(instance, now)
    }
    sampleByPeer.clear()
    currentPeers.forEach((value, key) => sampleByPeer.set(key, value))
    for (const key of lastSample.keys()) if (!(key in next.runtime)) lastSample.delete(key)
    traffic.value = nextTraffic
    for (const [instance, info] of Object.entries(next.runtime)) {
      if (instance === oneClickInstance) continue
      if (info.error_msg && shownErrors.get(instance) !== info.error_msg) {
        shownErrors.set(instance, info.error_msg)
        notify(networkError(info.error_msg), true)
      } else if (!info.error_msg) shownErrors.delete(instance)
    }
    if (!selectedProfile.value || !next.profiles.some(profile => profile.instance_name === selectedProfile.value)) {
      selectedProfile.value = next.profiles.find(profile => next.runtime[profile.instance_name])?.instance_name || next.profiles[0]?.instance_name || ''
    }
  } catch (error) {
    if (changingNetwork || generation !== snapshotGeneration) return
    snapshotStale.value = true
    if (/管理员后台已退出/.test(errorText(error))) helperExited.value = true
    if (Date.now() - lastSnapshotErrorAt > 30000) {
      lastSnapshotErrorAt = Date.now()
      notify('EasyTier 状态读取失败：' + networkError(errorText(error)), true)
    }
  } finally {
    polling = false
    if (refreshPending && !changingNetwork) void refresh()
  }
}
async function checkPeerHealth() {
  if (healthPolling || !api.isDesktop || document.hidden || changingNetwork) return
  if (!polling && lastSnapshotAt && Date.now() - lastSnapshotAt > 12000) snapshotStale.value = true
  if (snapshotStale.value) return
  healthPolling = true
  const generation = snapshotGeneration
  try {
    await Promise.all(Object.entries(runtime.value).map(async ([instance, info]) => {
      const list = deviceLists.value[instance]
      const source = list.find(device => device.local)?.ip
      const noTun = profiles.value.find(profile => profile.instance_name === instance)?.no_tun
      if (!info.running || info.error_msg || noTun || info.tun_ready === false || !source || source === '--' ||
          Date.now() - (lastTunRxAt.get(instance) || 0) < 10000) { clearHealth(instance); return }
      const peers = [...new Set(list.filter(device => !device.local && device.connection !== 'server' && device.ip !== '--' && device.ip !== source)
        .sort((a, b) => (a.latency || Infinity) - (b.latency || Infinity)).map(device => device.ip))]
      if (!peers.length) { clearHealth(instance); return }
      const offset = (probeOffsets.get(instance) || 0) % peers.length
      const targets = peers.slice(offset, offset + 3)
      probeOffsets.set(instance, (offset + targets.length) % peers.length)
      const reachable = await api.probePeers(source, targets)
      if (generation !== snapshotGeneration || snapshotStale.value || !runtime.value[instance]?.running ||
          source !== deviceLists.value[instance]?.find(device => device.local)?.ip) return
      if (reachable !== false || Date.now() - (lastTunRxAt.get(instance) || 0) < 10000) {
        clearHealth(instance)
        return
      }
      const failures = (healthFailures.get(instance) || 0) + 1
      healthFailures.set(instance, failures)
      peerReachability.value[instance] = failures < Math.max(3, Math.ceil(peers.length / 3))
    }))
  } catch (error) {
    if (generation === snapshotGeneration && Date.now() - lastHealthErrorAt > 30000) {
      lastHealthErrorAt = Date.now()
      notify(errorText(error), true)
    }
  } finally { healthPolling = false }
}
function resumePolling() {
  if (!document.hidden) void refresh()
}
onMounted(() => {
  void api.windowReady().catch(console.error)
  void api.localProfiles().then(list => {
    if (!data.value) initialProfiles.value = list
  }).catch(() => { /* The full snapshot reports any configuration error. */ })
  void refresh()
  document.addEventListener('visibilitychange', resumePolling)
  timer = setInterval(resumePolling, 2000)
  healthTimer = setInterval(() => { void checkPeerHealth() }, 5000)
})
onUnmounted(() => {
  document.removeEventListener('visibilitychange', resumePolling)
  if (timer) clearInterval(timer)
  if (healthTimer) clearInterval(healthTimer)
  if (startupTimer) clearInterval(startupTimer)
  if (noticeTimer) clearTimeout(noticeTimer)
})
function toggleTheme() {
  darkMode.value = !darkMode.value
  localStorage.setItem(themeStorageKey, darkMode.value ? 'dark' : 'light')
  document.documentElement.dataset.theme = darkMode.value ? 'dark' : 'light'
}

async function performRoom(label: string, action: () => Promise<unknown>) {
  if (busy.value || (!canStart.value && !oneClickRunning.value)) return
  busy.value = label
  const closingRoom = label === '关闭房间' || label === '离开房间'
  beginChange(oneClickInstance)
  linkMessage.value = ''
  try {
    await action()
    if (closingRoom) stopped(oneClickInstance, false)
    else {
      if (data.value) data.value = { ...data.value, runtime: { ...data.value.runtime, [oneClickInstance]: { running: false } } }
      beginStartupRefresh()
    }
    linkMessage.value = label === '创建房间' ? '正在启动房间…' : label === '加入房间' ? '正在发现房主…' : label === '关闭房间' ? '已停止联机房间。' : '已离开联机房间。'
    linkMessageError.value = false
  } catch (error) {
    linkMessage.value = networkError(errorText(error))
    linkMessageError.value = true
    notify(linkMessage.value, true)
  } finally { finishChange() }
}

function go(next: Page) {
  profileMenuOpen.value = ''
  page.value = next
  if (next === 'server' && !publicList.value.length) void loadPublic()
}
function selectSidebarPage(id: string) { go(id as Page) }
function profileName(profile: Profile) { return profile.network_label?.trim() || profile.network_name || '未命名网络' }
function deviceIconKey(instance: string, id: string) { return JSON.stringify([instance, id]) }
function deviceIconType(instance: string, id: string) { return data.value?.device_icons?.[deviceIconKey(instance, id)] || 'wifi' }
function editDeviceIcon(instance: string, device: { id: string; hostname: string }) {
  deviceIconTarget.value = { key: deviceIconKey(instance, device.id), hostname: device.hostname }
}
async function selectDeviceIcon(type: string) {
  const target = deviceIconTarget.value
  if (!target || !data.value || busy.value) return
  busy.value = '修改设备图标'
  try {
    const icons = { ...data.value.device_icons, [target.key]: type }
    await api.saveDeviceIcons(icons)
    data.value = { ...data.value, device_icons: icons }
    deviceIconTarget.value = null
    notify('设备图标已更新')
  } catch (error) { notify(errorText(error), true) }
  finally { busy.value = '' }
}
function stateOf(instance: string) {
  if (pendingInstance.value === instance) return busy.value === '停止网络' ? '正在断开' : '正在启动'
  if (helperExited.value) return '后台已退出'
  if (snapshotStale.value) return '状态待确认'
  if (!data.value) return '读取状态中'
  const info = runtime.value[instance]
  if (!info) return '已断开'
  if (info.error_msg) return '连接异常'
  if (!info.running) return '正在启动'
  const list = deviceLists.value[instance]
  const noTun = profiles.value.find(profile => profile.instance_name === instance)?.no_tun
  if (!noTun) {
    const local = list.find(device => device.local)
    if (!local || local.ip === '--') return '获取地址中'
    if (info.tun_ready === false) return '网卡未就绪'
  }
  if (!list.some(device => !device.local && device.connection !== 'server' && device.ip !== '--')) return '等待节点'
  if (peerReachability.value[instance] === false) return '设备未响应'
  return '运行中'
}
function profileReachable(instance: string) { return stateOf(instance) === '运行中' }
function closeMenuOnBlur(event: FocusEvent) {
  if (event.relatedTarget instanceof Node && !(event.currentTarget as HTMLElement).contains(event.relatedTarget)) profileMenuOpen.value = ''
}
function toggleProfileMenu(instance: string) {
  profileMenuOpen.value = profileMenuOpen.value === instance ? '' : instance
}
function selectRoomMode(mode: 'host' | 'guest') {
  if (oneClickRunning.value || busy.value) return
  onlineMode.value = mode
  linkMessage.value = ''
  linkMessageError.value = false
}
async function pasteGuestCode() {
  try { guestCode.value = (await navigator.clipboard.readText()).trim() }
  catch { notify('读取剪贴板失败，请直接粘贴联机码', true) }
}
function splitLines(value: string) { return value.split(/\r?\n/).map(item => item.trim()).filter(Boolean) }
async function openEditor(profile?: Profile) {
  if (profile && !canStart.value) { notify('请等待网络状态更新后再编辑配置'); return }
  if (profile && runtime.value[profile.instance_name]) { notify('请先停止网络，再编辑配置', true); return }
  try {
    draft.value = profile ? structuredClone(toRaw(profile)) : await api.newProfile()
    copySource.value = ''
    editTab.value = 'basic'
    chooseServers.value = false
    showSecret.value = false
    fillLines()
    listenPort.value = portFromListeners(splitLines(lines.value.listen_addresses || ''))
    listenPortChanged.value = false
    editorOpen.value = true
    if (!publicList.value.length) void loadPublic()
  } catch (error) { notify(errorText(error), true) }
}
function fillLines() {
  if (!draft.value) return
  lines.value = Object.fromEntries(lineKeys.map(key => [key, Array.isArray(draft.value?.[key]) ? (draft.value[key] as string[]).join('\n') : '']))
}
function portFromListeners(addresses: string[]): string {
  if (addresses.length !== 2) return ''
  const tcp = addresses.find(address => address.startsWith('tcp://0.0.0.0:'))?.slice('tcp://0.0.0.0:'.length)
  const udp = addresses.find(address => address.startsWith('udp://0.0.0.0:'))?.slice('udp://0.0.0.0:'.length)
  return tcp && tcp === udp && /^[0-9]+$/.test(tcp) && Number(tcp) >= 1 && Number(tcp) <= 65535 ? tcp : ''
}
function editListenPort(value: string) {
  listenPort.value = value
  listenPortChanged.value = true
  if (/^[0-9]+$/.test(value) && Number(value) >= 1 && Number(value) <= 65535) {
    const port = String(Number(value))
    lines.value.listen_addresses = ['tcp://0.0.0.0:' + port, 'udp://0.0.0.0:' + port].join(String.fromCharCode(10))
  }
}
function editListeners(value: string) {
  lines.value.listen_addresses = value
  listenPort.value = portFromListeners(splitLines(value))
  listenPortChanged.value = false
}
function copyProfile() {
  const source = profiles.value.find(profile => profile.instance_name === copySource.value)
  if (!source || !draft.value) return
  const id = draft.value.instance_name
  draft.value = { ...structuredClone(toRaw(source)), instance_name: id }
  fillLines()
  listenPort.value = portFromListeners(splitLines(lines.value.listen_addresses || ''))
  listenPortChanged.value = false
  notify('已复制配置内容，请检查网络名称与密钥')
}
function toggleServer(url: string) {
  const list = splitLines(lines.value.servers || '')
  lines.value.servers = (list.includes(url) ? list.filter(item => item !== url) : [...list, url]).join('\n')
}
async function saveEditor() {
  if (!draft.value) return
  const profile = structuredClone(toRaw(draft.value))
  profile.network_name = profile.network_name.trim()
  profile.network_label = profile.network_label.trim()
  profile.hostname = profile.hostname.trim()
  lineKeys.forEach(key => { profile[key] = splitLines(lines.value[key] || '') })
  if (listenPortChanged.value) {
    if (!/^[0-9]+$/.test(listenPort.value) || Number(listenPort.value) < 1 || Number(listenPort.value) > 65535) {
      notify('本机监听端口必须为 1 到 65535', true); return
    }
    const port = String(Number(listenPort.value))
    profile.listen_addresses = ['tcp://0.0.0.0:' + port, 'udp://0.0.0.0:' + port]
  }
  if (!profile.network_name || !(profile.servers as string[]).length) { notify('请填写网络名称和至少一个入口服务器', true); return }
  if (!profile.dhcp) {
    const value = String(profile.ipv4 || '').trim()
    const parts = value.split('/')
    const octets = parts[0].split('.').map(Number)
    if (parts.length > 2 || octets.length !== 4 || octets.some(item => !Number.isInteger(item) || item < 0 || item > 255) ||
      (parts[1] !== undefined && (!/^\d+$/.test(parts[1]) || +parts[1] < 1 || +parts[1] > 32))) {
      notify('固定虚拟 IP 格式不正确，例如 10.0.0.2/24', true); return
    }
  }
  if (profile.mtu && (!Number.isInteger(Number(profile.mtu)) || Number(profile.mtu) < 1 || Number(profile.mtu) > 1380)) {
    notify('MTU 必须为 1 到 1380', true); return
  }
  await perform('保存配置', async () => { await api.saveProfile(profile); editorOpen.value = false; selectedProfile.value = profile.instance_name })
}
async function removeProfile(profile: Profile) {
  if (!confirm('确定删除“' + profileName(profile) + '”吗？')) return
  await perform('删除配置', () => api.deleteProfile(profile.instance_name))
}
function exportProfile(profile: Profile) {
  const url = URL.createObjectURL(new Blob([JSON.stringify(profile, null, 2)], { type: 'application/json' }))
  const link = document.createElement('a')
  link.href = url
  link.download = (profile.network_name || 'kotier-network') + '.json'
  link.click()
  setTimeout(() => URL.revokeObjectURL(url), 1000)
}
async function importFile(event: Event) {
  const input = event.target as HTMLInputElement
  const file = input.files?.[0]
  input.value = ''
  if (file) await perform('导入配置', async () => api.importProfile(await file.text()))
}
async function loadPublic() {
  if (publicLoading.value) return
  publicLoading.value = true
  publicError.value = ''
  try {
    publicList.value = await api.publicNodes()
    if (!publicList.value.some(node => node.id === selectedPublicId.value)) selectedPublicId.value = publicList.value[0]?.id ?? null
  }
  catch (error) { publicError.value = errorText(error) }
  finally { publicLoading.value = false }
}
async function addToProfile(url: string) {
  if (!canStart.value) { notify('请等待网络状态更新后再修改配置'); return }
  const source = currentProfile.value
  if (!source) { notify('请先选择网络配置', true); return }
  if (runtime.value[source.instance_name]) { notify('请先停止所选网络，再修改入口服务器', true); return }
  if (source.servers.includes(url)) { notify('该节点已经在配置里'); return }
  await perform('加入配置', () => api.saveProfile({ ...source, servers: [...source.servers, url] }))
}
async function favoriteSelectedPublicNode() {
  const node = selectedPublicNode.value
  if (!node) { notify('请先选择一个社区公共节点', true); return }
  await addFavorite({ name: node.description, url: node.url })
}
async function addFavorite(node?: { name: string; url: string }) {
  const name = (node?.name || favoriteName.value).trim()
  const url = (node?.url || favoriteUrl.value).trim()
  if (!url.includes('://')) { notify('服务器地址需要包含协议，例如 tcp://', true); return }
  if (favorites.value.some(item => item.url === url)) { notify('该服务器已收藏'); return }
  await perform('收藏节点', () => api.saveFavorites([...favorites.value, { name: name || url, url }]))
  if (!node) { favoriteName.value = ''; favoriteUrl.value = '' }
}
async function removeFavorite(item: Favorite) {
  await perform('移除收藏', () => api.saveFavorites(favorites.value.filter(entry => entry.url !== item.url)))
  if (selectedFavoriteUrl.value === item.url) selectedFavoriteUrl.value = ''
}
async function copy(value: string) {
  try { await navigator.clipboard.writeText(value); notify('已复制到剪贴板') }
  catch { notify('复制失败，请检查剪贴板权限', true) }
}
async function shareAddress() {
  const address = directAddress.value
  if (address === '--') return
  try {
    if (navigator.share) { await navigator.share({ title: 'Kotier 本机直连地址', text: address }); notify('已打开系统分享') }
    else await copy(address)
  } catch (error) {
    if (error instanceof Error && error.name !== 'AbortError') notify(errorText(error), true)
  }
}
async function toggleDirectIpMode() {
  const profile = currentProfile.value
  if (!profile || directAddress.value === '--') return
  const ip = directAddress.value
  const restoreDhcp = profile.dhcp === false
  const updated = { ...profile, dhcp: restoreDhcp, ipv4: restoreDhcp ? '' : ip }
  await perform(restoreDhcp ? '恢复 DHCP' : '固定虚拟 IP', async () => {
    await api.saveProfile(updated)
    selectedProfile.value = updated.instance_name
  })
  if (!messageError.value) notify(restoreDhcp ? '已恢复 DHCP 自动分配，下次启动生效' : `已固定 ${ip}，下次启动生效`)
}
async function toggleAutostart() {
  if (!data.value) return
  await perform(data.value.autostart ? '关闭开机启动' : '启用开机启动', () => api.setAutostart(!data.value!.autostart))
}
async function toggleAutoReconnect() {
  if (!data.value) return
  await perform(data.value.auto_reconnect ? '关闭自动回连' : '启用自动回连', () => api.setAutoReconnect(!data.value!.auto_reconnect))
}
async function toggleServiceMode() {
  if (!data.value) return
  const enabled = !data.value.service?.installed
  await perform(enabled ? '启用服务模式' : '关闭服务模式', () => api.setServiceMode(enabled))
}
async function startService() {
  await perform('启动网络服务', () => api.setServiceMode(true))
}
async function exitApp() {
  if (busy.value) return
  try { await api.exitApp() }
  catch (error) { notify(errorText(error), true) }
}
async function checkForUpdates() {
  if (updateChecking.value) return
  updateChecking.value = true
  updateInfo.value = null
  updateDownloaded.value = false
  updateStatus.value = '正在检查 GitHub Releases…'
  try {
    const update = await api.checkDesktopUpdate()
    if (!update) { updateStatus.value = `GitHub 没有较新的 Windows 安装版（当前 ${appVersion}）。`; return }
    updateInfo.value = update
    updateStatus.value = `发现新版本 ${update.version}（当前 ${appVersion}），可从 GitHub 下载。`
  } catch (error) { updateStatus.value = `检查失败：${errorText(error)}` }
  finally { updateChecking.value = false }
}
async function downloadUpdate() {
  if (!updateInfo.value || updateDownloading.value) return
  updateDownloading.value = true
  updateStatus.value = `正在从 GitHub 下载 ${updateInfo.value.version}…`
  try {
    const size = await api.downloadDesktopUpdate(updateInfo.value.version)
    updateDownloaded.value = true
    updateStatus.value = `下载并校验完成（${(size / 1024 / 1024).toFixed(1)} MB），可以安装 ${updateInfo.value.version}。`
  } catch (error) { updateStatus.value = `下载失败：${errorText(error)}` }
  finally { updateDownloading.value = false }
}
async function installUpdate() {
  if (!updateInfo.value || !updateDownloaded.value || updateInstalling.value) return
  updateInstalling.value = true
  updateStatus.value = `正在启动 ${updateInfo.value.version} 安装程序，Kotier 随后会关闭。`
  try { await api.installDesktopUpdate(updateInfo.value.version) }
  catch (error) { updateInstalling.value = false; updateStatus.value = `启动安装失败：${errorText(error)}` }
}
async function openCommunityStatus() {
  try { await api.openCommunityStatus() }
  catch (error) { notify(errorText(error), true) }
}
</script>

<template>
  <div class="shell" @contextmenu.prevent.stop @click="profileMenuOpen = ''" @keydown.esc="dismissOverlay">
    <CurveSidebar class="kotier-sidebar" :items="sidebarItems" :active-id="page" side="right"
      :inert="editorOpen || !!deviceIconTarget" aria-label="主导航" @update:active-id="selectSidebarPage">
      <template #brand><img class="brand" src="/kotier-brand.png" width="154" height="56" alt="Kotier" /></template>
      <template #icon="{ item }">
        <span class="nav-icon" :style="{ maskImage: 'url(' + pages.find(entry => entry.id === item.id)?.icon + ')' }"></span>
      </template>
      <template #foot>
        <button class="rail-action" @click="toggleTheme">
          <component :is="darkMode ? Sun : Moon" :size="17" />{{ darkMode ? '浅色模式' : '深色模式' }}
        </button>
        <button class="rail-action" :disabled="!!busy || !api.isDesktop" @click="exitApp"><LogOut :size="17" />退出程序</button>
        <div class="rail-version">v{{ appVersion }}</div>
      </template>
      <input ref="importInput" hidden type="file" accept=".json,.toml" @change="importFile" />
      <main :key="page" class="main">
        <div :class="['page', 'page-' + page]">
          <header class="page-heading">
            <h1>{{ selectedPage.name }}</h1>
            <template v-if="page === 'network'">
              <span class="status" :class="{ positive: api.isDesktop && data?.core_available && !snapshotStale }">
                {{ !api.isDesktop ? '界面预览' : snapshotStale ? '状态待确认' : !data ? '读取状态中' : data.core_available ? '核心已就绪' : '核心不可用' }}
              </span>
              <button class="button primary push" @click="openEditor()"><Plus :size="17" />添加网络</button>
            </template>
            <button v-if="page === 'server' && sourceTab === 'community'" class="button secondary push" :disabled="publicLoading" @click="loadPublic()">
              <RefreshCw :size="15" :class="{ spinning: publicLoading }" />{{ publicLoading ? '正在刷新…' : '刷新节点' }}
            </button>
            <button v-if="page === 'server' && sourceTab === 'favorites'" class="button primary push" :aria-expanded="favoriteEditorOpen" @click="favoriteEditorOpen = !favoriteEditorOpen">
              <component :is="favoriteEditorOpen ? X : Plus" :size="16" />{{ favoriteEditorOpen ? '收起表单' : '添加服务器' }}
            </button>
          </header>
          <div v-if="snapshotStale && (page === 'network' || page === 'online')" class="alert" role="alert">
            <CircleAlert :size="18" /><div><strong>{{ helperExited ? '管理员后台已退出' : '连接状态无法确认' }}</strong>
              <p>{{ helperExited ? '请关闭旧网络后重新运行。' : data?.service?.error || '暂时无法读取网络状态，正在重试。' }}</p>
            </div>
          </div>
          <template v-if="page === 'network'">
            <div v-if="!snapshotStale && data?.resume_error" class="alert" role="alert">
              <CircleAlert :size="18" /><div><strong>网络恢复失败</strong><p>{{ networkError(data.resume_error) }}</p></div>
            </div>
            <TrafficOverview :available="!!runningCount && !snapshotStale" :latency="aggregateLatency"
              :download="aggregateTraffic.down" :upload="aggregateTraffic.up" />
            <div class="summary-grid">
              <section class="panel address-panel">
                <div class="panel-head"><h2>本机直连地址</h2><span class="truncate" :title="directHostname">{{ directHostname }}</span></div>
                <div class="address-line">
                  <strong v-if="directAddress !== '--' && !snapshotStale" class="mono">{{ directAddress }}</strong>
                  <span v-else class="hint">{{ addressHint }}</span>
                  <span v-if="directAddress !== '--' && !snapshotStale" class="tag">{{ currentProfile?.dhcp ? '自动分配' : runtime[selectedProfile] ? '固定 IP' : '预设 IP' }}</span>
                </div>
                <div class="address-actions">
                  <button :disabled="!directActionsEnabled" @click="copy(directAddress)"><Copy :size="15" />复制 IP</button>
                  <button :disabled="!directActionsEnabled" @click="shareAddress"><Share2 :size="15" />分享 IP</button>
                  <button :disabled="!directActionsEnabled" @click="toggleDirectIpMode">
                    <component :is="currentProfile?.dhcp === false ? RotateCcw : Pin" :size="15" />{{ directIpModeText }}
                  </button>
                </div>
              </section>
              <section class="panel quick-panel">
                <div class="panel-head"><h2>快捷配置</h2></div>
                <div class="quick-actions">
                  <button @click="openEditor(currentProfile)"><span><Wifi :size="22" /></span>网络配置</button>
                  <button @click="go('server')"><span><Server :size="21" /></span>节点管理</button>
                  <button @click="importInput?.click()"><span><FileUp :size="21" /></span>导入配置</button>
                </div>
              </section>
            </div>
            <section class="panel profiles-panel">
              <div class="panel-head">
                <h2>我的网络 <span class="count">{{ profiles.length }}</span></h2>
                <button v-if="currentProfile" class="text-button" @click="exportProfile(currentProfile)"><FileDown :size="15" />导出配置</button>
              </div>
              <div v-if="!profiles.length && !data" role="status" class="empty">{{ snapshotStale ? '暂时无法读取配置，正在重试…' : '正在读取本机配置…' }}</div>
              <div v-else-if="!profiles.length" class="empty">
                <Network :size="26" /><strong>还没有网络配置</strong><p>添加网络，或从文件导入已有配置。</p>
                <button class="button secondary" @click="importInput?.click()"><FileUp :size="15" />导入配置</button>
              </div>
              <article v-for="profile in profiles" :key="profile.instance_name" class="profile"
                :class="{ selected: selectedProfile === profile.instance_name }">
                <div class="profile-row">
                  <button class="device-mark" :aria-label="'修改 ' + profile.hostname + ' 的设备图标'" title="修改设备图标"
                    @click="editDeviceIcon(profile.instance_name, { id: profile.hostname, hostname: profile.hostname })">
                    <DeviceIcon :type="deviceIconType(profile.instance_name, profile.hostname)" :dark="darkMode" :size="20" />
                    <Pencil class="icon-edit" :size="11" />
                  </button>
                  <button class="profile-choice" :aria-pressed="selectedProfile === profile.instance_name" @click="selectedProfile = profile.instance_name">
                    <strong class="truncate" :title="profileName(profile)">{{ profileName(profile) }}</strong>
                    <small class="truncate" :title="profile.network_name">{{ profile.network_name }}</small>
                  </button>
                  <span class="status" role="status" :class="{ positive: profileReachable(profile.instance_name), waiting: !!runtime[profile.instance_name] || pendingInstance === profile.instance_name, failed: !snapshotStale && !!runtime[profile.instance_name]?.error_msg }">
                    {{ stateOf(profile.instance_name) }}
                  </span>
                  <ToggleSwitch :checked="switchOn(profile.instance_name)" :pending="pendingInstance === profile.instance_name"
                    :label="'运行网络 ' + profileName(profile)" :disabled="!!busy || (!canStart && !runtime[profile.instance_name])"
                    @toggle="toggleNetwork(profile.instance_name)" />
                  <div class="menu-anchor" @focusout="closeMenuOnBlur">
                    <button class="icon-button" :disabled="!canStart || !!busy" :aria-label="profileName(profile) + ' 的更多操作'"
                      :aria-expanded="profileMenuOpen === profile.instance_name" @click.stop="toggleProfileMenu(profile.instance_name)"><Ellipsis :size="19" /></button>
                    <div v-if="profileMenuOpen === profile.instance_name" class="profile-menu">
                      <button :disabled="!!runtime[profile.instance_name]" @click="openEditor(profile)"><Pencil :size="15" />编辑配置</button>
                      <button @click="exportProfile(profile)"><FileDown :size="15" />导出配置</button>
                      <button class="danger" :disabled="!!runtime[profile.instance_name]" @click="removeProfile(profile)"><Trash2 :size="15" />删除配置</button>
                    </div>
                  </div>
                </div>
                <p v-if="!snapshotStale && runtime[profile.instance_name]?.error_msg" class="profile-error" role="alert">{{ networkError(runtime[profile.instance_name].error_msg!) }}</p>
              </article>
            </section>
            <section v-if="currentProfile" class="panel device-panel">
              <div class="panel-head">
                <h2>内网设备 <span class="count">{{ visibleDevices.length }}</span></h2>
                <span class="truncate">{{ profileName(currentProfile) }}</span>
              </div>
              <DeviceList v-if="visibleDevices.length" :rows="visibleDevices" :dark="darkMode" :icon-type="deviceIconType" @edit="editDeviceIcon" @copy="copy" />
              <div v-else class="empty device-empty" role="status"><Monitor :size="24" />{{ devicesHint }}</div>
            </section>
          </template>

          <template v-else-if="page === 'online'">
            <section class="panel room-panel">
              <div class="tabs" role="group" aria-label="联机身份">
                <button :aria-pressed="onlineMode === 'host'" :disabled="oneClickRunning || !!busy" @click="selectRoomMode('host')"><Wifi :size="17" />创建房间</button>
                <button :aria-pressed="onlineMode === 'guest'" :disabled="oneClickRunning || !!busy" @click="selectRoomMode('guest')"><Network :size="17" />加入房间</button>
              </div>
              <div class="room-layout">
                <div class="room-form">
                  <template v-if="onlineMode === 'host'">
                    <h2>分享联机码</h2>
                    <p>把联机码发给好友，对方可通过手机或电脑加入。</p>
                    <div class="code-field">
                      <strong v-if="hostCode" class="mono">{{ hostCode }}</strong>
                      <span v-else>创建房间后生成联机码</span>
                      <button class="text-button" :disabled="!hostCode" @click="copy(hostCode)"><Copy :size="15" />复制</button>
                    </div>
                  </template>
                  <template v-else>
                    <h2>输入联机码</h2><p>使用房主分享的联机码，连接房间里的设备。</p>
                    <div class="code-field">
                      <input v-model="guestCode" aria-label="联机码" class="mono" placeholder="粘贴或输入联机码" :disabled="oneClickRunning" />
                      <button class="text-button" :disabled="oneClickRunning" @click="pasteGuestCode"><Clipboard :size="15" />粘贴</button>
                    </div>
                  </template>
                  <div class="room-actions">
                    <button class="button" :class="oneClickRunning ? 'stop' : 'primary'" :disabled="roomDisabled" @click="toggleRoom">
                      <RefreshCw v-if="pendingInstance === oneClickInstance" class="spinning" :size="16" /><Power v-else :size="16" />{{ roomAction }}
                    </button>
                    <span v-if="runningCount && !oneClickRunning">请先在<button class="text-button" @click="go('network')">网络页</button>断开当前连接</span>
                    <span v-else-if="!snapshotStale && linkMessage && !roomRuntimeError && linkMessage !== roomStatusText" :class="{ error: linkMessageError }">{{ linkMessage }}</span>
                  </div>
                </div>
                <div class="room-stats">
                  <div class="room-status" role="status"><Radio :size="18" />{{ snapshotStale ? '状态待确认' : roomStatusText }}</div>
                  <dl>
                    <div><dt>网络号</dt><dd>{{ oneClickRunning && !snapshotStale ? oneClickCode?.network || '—' : '—' }}</dd></div>
                    <div><dt>本机 IP</dt><dd class="mono">{{ roomLocalIp !== '--' && !snapshotStale ? roomLocalIp : '—' }}</dd></div>
                    <div v-if="onlineMode === 'host'"><dt>其他设备</dt><dd>{{ oneClickRunning && !snapshotStale ? roomPeerCount + ' 台' : '—' }}</dd></div>
                    <div v-else><dt>房主 IP</dt><dd class="mono">{{ roomHostIp !== '--' && !snapshotStale ? roomHostIp : '—' }}</dd></div>
                  </dl>
                </div>
              </div>
            </section>
            <section class="panel device-panel">
              <div class="panel-head"><h2>当前在线设备 <span class="count">{{ snapshotStale ? 0 : allDevices.length }}</span></h2></div>
              <DeviceList v-if="!snapshotStale && allDevices.length" :rows="allDevices" show-network :dark="darkMode" :icon-type="deviceIconType" @edit="editDeviceIcon" @copy="copy" />
              <div v-else class="empty"><Users :size="28" /><strong>{{ snapshotStale ? '设备状态待确认' : '暂无在线设备' }}</strong><p v-if="!snapshotStale">{{ oneClickRunning ? '正在发现房间里的设备…' : '创建或加入房间后，设备会显示在这里。' }}</p></div>
            </section>
          </template>

          <template v-else-if="page === 'server'">
            <section class="panel server-panel">
              <div class="tabs" role="group" aria-label="节点来源">
                <button :aria-pressed="sourceTab === 'community'" @click="sourceTab = 'community'"><Globe :size="16" />社区公共节点 <span class="count">{{ publicList.length }}</span></button>
                <button :aria-pressed="sourceTab === 'favorites'" @click="sourceTab = 'favorites'"><Star :size="16" />服务器收藏 <span class="count">{{ favorites.length }}</span></button>
              </div>
              <template v-if="sourceTab === 'community'">
                <div class="server-note">
                  <span>社区公共节点，由“刚刚”提供。</span>
                  <a :href="communityStatusUrl" target="_blank" rel="noopener noreferrer" @click.prevent="openCommunityStatus">easytier公共社区节点 <ArrowUpRight :size="15" /></a>
                </div>
                <div v-if="publicLoading && !publicList.length" class="empty" role="status"><RefreshCw class="spinning" :size="22" />正在加载社区节点…</div>
                <div v-else-if="publicError" class="empty" role="alert"><CircleAlert :size="25" /><strong>加载失败</strong><p>{{ publicError }}</p><button class="button secondary" @click="loadPublic()">重试</button></div>
                <div v-else-if="!publicList.length" class="empty"><Globe :size="26" /><strong>暂无公共节点</strong><p>{{ api.isDesktop ? '请稍后刷新节点列表。' : '打开桌面客户端查看实时节点。' }}</p></div>
                <template v-else>
                  <div class="node-grid table-label"><span>节点与地址</span><span>分组</span><span>状态</span><span>延迟</span></div>
                  <div class="node-list">
                    <button v-for="node in publicList" :key="node.id" class="node-grid selectable-row" :aria-pressed="selectedPublicId === node.id" @click="selectedPublicId = node.id">
                      <span class="identity"><span class="node-mark"><Server :size="17" /></span><span class="identity-text"><strong>{{ node.description || node.url }}</strong><small class="mono">{{ node.url }}</small></span></span>
                      <span class="node-group">{{ node.group || '—' }}</span>
                      <span class="status" :class="{ positive: node.status === 1 }">{{ node.status == null ? '未知' : node.status === 1 ? '在线' : '离线' }}</span>
                      <span class="latency">{{ node.ping == null ? '—' : node.ping + ' ms' }}</span>
                    </button>
                  </div>
                </template>
              </template>
              <template v-else>
                <form v-if="favoriteEditorOpen" class="favorite-form" @submit.prevent="addFavorite()">
                  <label class="field"><span>名称</span><input v-model="favoriteName" placeholder="例如：家用入口" /></label>
                  <label class="field"><span>服务器地址</span><input v-model="favoriteUrl" required placeholder="tcp://example.com:11010" /></label>
                  <button class="button primary" :disabled="!!busy" type="submit"><Plus :size="15" />保存收藏</button>
                </form>
                <div v-else class="server-note">选择收藏的入口服务器，双击可复制地址。</div>
                <div v-if="!favorites.length" class="empty"><Star :size="26" /><strong>还没有收藏</strong><p>可以收藏社区公共节点，也可以手动添加服务器。</p></div>
                <div v-else class="node-list">
                  <button v-for="item in favorites" :key="item.url" class="identity selectable-row" :aria-pressed="selectedFavoriteUrl === item.url"
                    @click="selectedFavoriteUrl = item.url" @dblclick="copy(item.url)">
                    <span class="node-mark favorite"><Star :size="17" fill="currentColor" /></span>
                    <span class="identity-text"><strong>{{ item.name }}</strong><small class="mono">{{ item.url }}</small></span>
                    <Check v-if="selectedFavoriteUrl === item.url" class="push" :size="17" />
                  </button>
                </div>
              </template>
              <footer class="node-tools">
                <div class="target-picker">
                  <span>目标网络</span>
                  <StyledSelect v-model="selectedProfile" :options="profileOptions.slice(1)" :disabled="!profiles.length || !!busy" placeholder="暂无配置" label="选择目标网络" />
                </div>
                <div class="actions">
                  <button class="button secondary" :disabled="!pickedServer" @click="pickedServer && copy(pickedServer.url)"><Copy :size="15" />复制地址</button>
                  <button v-if="sourceTab === 'community'" class="button secondary" :disabled="!pickedServer || !!busy" @click="favoriteSelectedPublicNode"><Star :size="15" />收藏节点</button>
                  <button v-else class="button secondary danger" :disabled="!selectedFavorite || !!busy" @click="selectedFavorite && removeFavorite(selectedFavorite)"><Trash2 :size="15" />移除收藏</button>
                  <button class="button primary" :disabled="!pickedServer || !currentProfile || !!busy" @click="pickedServer && addToProfile(pickedServer.url)"><Plus :size="16" />加入选中配置</button>
                </div>
              </footer>
            </section>
          </template>

          <template v-else>
            <section class="panel settings-panel">
              <div class="setting-row">
                <div><h2>外观</h2><p>选择客户端的显示模式。</p></div>
                <div class="theme-picker" role="group" aria-label="外观">
                  <button :aria-pressed="!darkMode" @click="darkMode && toggleTheme()"><Sun :size="16" />浅色</button>
                  <button :aria-pressed="darkMode" @click="!darkMode && toggleTheme()"><Moon :size="16" />深色</button>
                </div>
              </div>
            </section>
            <section class="panel settings-panel">
              <h2>启动与连接</h2>
              <div class="setting-row">
                <div><strong>服务模式</strong><span v-if="data?.service?.installed" class="status" :class="{ positive: data.service.running }">{{ data.service.state }}</span>
                  <p>开机时在后台恢复网络，无需登录 Windows 或打开 Kotier。</p>
                  <p v-if="data?.service?.error" class="error" role="alert">{{ data.service.error }}</p>
                  <p v-else-if="!data?.service?.installed">请先连接要恢复的网络。首次启用需要管理员授权。</p>
                </div>
                <div class="actions">
                  <button v-if="data?.service?.installed && !data.service.running" class="button secondary" :disabled="!!busy" @click="startService">启动服务</button>
                  <ToggleSwitch label="服务模式" :checked="!!data?.service?.installed" :disabled="!!busy || !api.isDesktop || !data" @toggle="toggleServiceMode" />
                </div>
              </div>
              <div class="setting-row">
                <div><strong>开机启动</strong><p>{{ data?.service?.installed ? '服务模式已接管开机组网，需要时可手动打开客户端。' : '登录 Windows 后自动打开 Kotier。' }}</p></div>
                <ToggleSwitch label="开机启动" :checked="!!data?.autostart" :disabled="!data || !!busy || !!data.service?.installed" @toggle="toggleAutostart" />
              </div>
              <div class="setting-row">
                <div><strong>自动回连</strong><p>{{ data?.service?.installed ? '服务会在开机时恢复上次连接的网络。' : '开启开机启动后，可在登录时恢复上次连接的网络。' }}手动断开的网络不会回连。</p></div>
                <ToggleSwitch label="自动回连" :checked="!!data?.auto_reconnect || !!data?.service?.installed" :disabled="!!busy || !data?.autostart || !!data.service?.installed" @toggle="toggleAutoReconnect" />
              </div>
            </section>
            <section class="panel settings-panel">
              <h2>版本与配置</h2>
              <div class="setting-row">
                <div><strong>当前版本</strong><span class="tag">{{ appVersion }}</span><p role="status">{{ updateStatus }}</p></div>
                <div class="actions">
                  <button v-if="updateInfo && !updateDownloaded" class="button primary" :disabled="updateDownloading" @click="downloadUpdate"><RefreshCw v-if="updateDownloading" :size="15" class="spinning" /><FileDown v-else :size="15" />{{ updateDownloading ? '正在下载…' : '下载更新' }}</button>
                  <button v-if="updateDownloaded" class="button primary" :disabled="updateInstalling" @click="installUpdate"><Download v-if="!updateInstalling" :size="15" />{{ updateInstalling ? '正在启动安装…' : '安装并重启' }}</button>
                  <button class="button secondary" :disabled="updateChecking || updateDownloading || updateInstalling" @click="checkForUpdates"><RefreshCw :size="15" :class="{ spinning: updateChecking }" />{{ updateChecking ? '正在检查…' : '检测更新' }}</button>
                </div>
              </div>
              <div class="setting-row">
                <div><strong>配置目录</strong><p class="mono">{{ data?.data_directory || (api.isDesktop ? '正在读取…' : '仅桌面客户端可用') }}</p></div>
                <button class="button secondary" :disabled="!api.isDesktop || !!busy" @click="perform('打开配置目录', api.openConfigDir)"><FolderOpen :size="15" />打开目录</button>
              </div>
            </section>
            <section class="panel about-panel" aria-label="关于 Kotier">
              <div class="about-identity"><img src="/app-logo.png" alt="" width="46" height="46" /><h2>Kotier</h2></div>
              <div class="poem"><span>Kiss 流过万重墙，</span><span>One 坐标连线长。</span><span>Tunnel 凿穿千门锁，</span><span>Inside 灯火不熄光。</span><span>Every 端口皆相认，</span><span>Road 通向咫尺旁。</span></div>
              <div class="about-links">
                <button class="text-button" @click="api.openProjectSite()">项目网站<ArrowUpRight :size="15" /></button>
                <a href="https://github.com/wottyup/kotier" title="https://github.com/wottyup/kotier" @click.prevent="api.openProjectRepository()">GitHub<ArrowUpRight :size="15" /></a>
              </div>
            </section>
          </template>
        </div>
      </main>
    </CurveSidebar>
    <div v-if="message" class="toast" :class="{ error: messageError }" role="status">
      <component :is="messageError ? CircleAlert : Info" :size="17" /><span>{{ message }}</span>
      <button class="icon-button" aria-label="关闭提示" @click="message = ''"><X :size="15" /></button>
    </div>

    <div v-if="deviceIconTarget" class="modal-backdrop" @click.self="deviceIconTarget = null"><div ref="iconDialog" tabindex="-1" class="device-icon-dialog" role="dialog" aria-modal="true" :aria-label="'修改 ' + deviceIconTarget.hostname + ' 的设备图标'"><div class="device-icon-dialog-head"><div><h2>修改设备图标</h2><p>{{ deviceIconTarget.hostname }}</p></div><button class="close-button" aria-label="关闭" @click="deviceIconTarget = null"><X :size="19" /></button></div><div class="device-icon-options"><button v-for="option in deviceIconOptions" :key="option.type" class="device-icon-option" :class="{ selected: data?.device_icons?.[deviceIconTarget.key] === option.type || (!data?.device_icons?.[deviceIconTarget.key] && option.type === 'wifi') }" :disabled="!!busy" @click="selectDeviceIcon(option.type)"><span class="device-icon-preview"><DeviceIcon :type="option.type" :dark="darkMode" :size="26" /></span><span>{{ option.label }}</span></button></div></div></div>
    <div v-if="editorOpen && draft" class="modal-backdrop" @click.self="editorOpen = false"><div ref="profileDialog" tabindex="-1" class="editor" role="dialog" aria-modal="true" aria-label="网络配置"><header class="editor-head"><div><h2>{{ profiles.some(item => item.instance_name === draft?.instance_name) ? '编辑网络配置' : '添加网络配置' }}</h2></div><button class="close-button" aria-label="关闭" @click="editorOpen = false"><X :size="19" /></button></header>
        <div v-if="!profiles.some(item => item.instance_name === draft?.instance_name) && profiles.length" class="copy-strip"><span>从已有配置复制</span><StyledSelect v-model="copySource" :options="profileOptions" placeholder="选择网络配置" label="选择要复制的网络配置"/><button class="button secondary" :disabled="!copySource" @click="copyProfile()">复制配置</button></div>
        <div class="editor-tabs"><button :class="{ active: editTab === 'basic' }" @click="editTab = 'basic'">基础信息</button><button :class="{ active: editTab === 'route' }" @click="editTab = 'route'">路由与地址</button><button :class="{ active: editTab === 'advanced' }" @click="editTab = 'advanced'">高级网络</button></div>
        <div :key="editTab" class="editor-body"><template v-if="editTab === 'basic'"><div class="editor-section"><div class="form-title"><h3>网络标识</h3><p>名称和密钥必须与同一网络的设备一致。</p></div><div class="form-grid"><label class="field"><span>配置名称</span><input v-model="draft.network_label" placeholder="我的内网" /></label><label class="field"><span>本机设备名称</span><input v-model="draft.hostname" placeholder="这台电脑的名称" /></label><label class="field"><span>网络名称</span><input v-model="draft.network_name" placeholder="网络名称" /></label><label class="field"><span>网络密钥</span><span class="secret-wrap"><input v-model="draft.network_secret" :type="showSecret ? 'text' : 'password'" placeholder="网络密钥" /><button type="button" @click="showSecret = !showSecret">{{ showSecret ? '隐藏' : '显示' }}</button></span></label></div></div>
            <div class="editor-section"><div class="editor-section-head"><div class="form-title"><h3>入口服务器</h3><p>每行一个地址，可选收藏或公共节点。</p></div><button class="button secondary" @click="chooseServers = !chooseServers">{{ chooseServers ? '收起节点' : '选择已有节点' }}</button></div><div v-if="chooseServers" class="server-picker"><label v-for="item in selectableServers" :key="item.url" class="pick-row"><input type="checkbox" :checked="splitLines(lines.servers || '').includes(item.url)" @change="toggleServer(item.url)" /><span><strong>{{ item.name }}</strong><small>{{ item.url }}</small></span></label><div v-if="!selectableServers.length" class="helper">暂无收藏或已加载的社区节点。</div></div><textarea aria-label="入口服务器" v-model="lines.servers" rows="2" placeholder="tcp://example.com:11010"></textarea></div>
            <div class="editor-section"><div class="editor-section-head"><h3>虚拟 IP 与本机端口</h3><label class="check-row"><input v-model="draft.dhcp" type="checkbox" />自动分配虚拟 IP</label></div><div class="form-grid"><label class="field"><span>固定虚拟 IP</span><input v-model="draft.ipv4" :disabled="draft.dhcp" placeholder="10.0.0.2/24" /></label><label class="field"><span>本机监听端口（TCP/UDP）</span><input :value="listenPort" type="text" inputmode="numeric" pattern="[0-9]*" placeholder="例如 11010" @input="editListenPort(($event.target as HTMLInputElement).value)" /></label></div></div></template>
          <template v-else-if="editTab === 'route'"><div class="editor-section"><h3>路由与网络范围</h3><p>多个地址分行填写，原有配置的其他字段会保留。</p><div class="form-grid"><label class="field"><span>自定义路由</span><textarea v-model="lines.custom_routes" rows="4"></textarea></label><label class="field"><span>退出节点</span><textarea v-model="lines.exit_nodes" rows="4"></textarea></label><label class="field"><span>子网代理（CIDR -&gt; 映射 CIDR）</span><textarea v-model="lines.proxy_networks" rows="4"></textarea></label><label class="field"><span>网络白名单</span><textarea v-model="lines.foreign_network_whitelist" rows="4"></textarea></label></div><label class="check-row"><input v-model="draft.foreign_network_whitelist_enabled" type="checkbox" />仅允许白名单中的网络</label></div></template>
          <template v-else><div class="editor-section"><h3>原始监听地址</h3><p>特殊配置可逐行编辑；修改此处会同步本机监听端口。</p><textarea aria-label="原始监听地址" :value="lines.listen_addresses" rows="2" @input="editListeners(($event.target as HTMLTextAreaElement).value)"></textarea></div><div class="editor-section"><h3>传输参数</h3><p>通常保持默认值即可。</p><div class="form-grid"><label class="field"><span>MTU</span><input v-model.number="draft.mtu" type="number" min="1" max="1380" placeholder="默认" /></label><label class="field"><span>TUN 设备名称</span><input v-model="draft.dev_name" placeholder="默认" /></label><label class="field"><span>默认协议</span><StyledSelect v-model="protocolSelection" :options="protocolOptions" label="选择默认协议"/></label><label class="field"><span>加密算法</span><StyledSelect v-model="encryptionSelection" :options="encryptionOptions" label="选择加密算法"/></label></div></div><div class="editor-section"><h3>连接与中继</h3><div class="flag-grid"><label v-for="[key, title] in generalFlags" :key="key" class="check-row"><input v-model="draft[key]" type="checkbox" />{{ title }}</label></div></div><div class="editor-section"><h3>P2P 与系统网络</h3><div class="flag-grid"><label v-for="[key, title] in p2pFlags" :key="key" class="check-row"><input v-model="draft[key]" type="checkbox" />{{ title }}</label></div></div></template>
        </div><footer class="editor-foot"><button class="button tertiary" @click="editorOpen = false">取消</button><button class="button primary" :disabled="!!busy" @click="saveEditor()">保存配置</button></footer>
      </div></div>
  </div>
</template>
