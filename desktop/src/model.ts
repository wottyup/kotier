export type Profile = {
  instance_name: string
  network_label: string
  network_name: string
  network_secret: string
  hostname: string
  dhcp: boolean
  ipv4?: string
  servers: string[]
  listen_addresses: string[]
  [key: string]: unknown
}
export type Favorite = { name: string; url: string; is_default?: boolean }
export type PublicNode = { id: number; description: string; url: string; group: string; status?: number | null; ping?: number | null }
export type Instance = {
  running?: boolean; error_msg?: string | null; my_node_info?: Record<string, unknown>
  routes?: Record<string, unknown>[]; peers?: Record<string, unknown>[]
  tun_ready?: boolean; tun_rx_bytes?: number; core_heartbeat_age_ms?: number
}
export type Snapshot = {
  profiles: Profile[]
  favorites: Favorite[]
  device_icons: Record<string, string>
  runtime: Record<string, Instance>
  core_available: boolean
  data_directory: string
  autostart: boolean
  auto_reconnect: boolean
  service?: { installed: boolean; running: boolean; state: string; error?: string | null }
  one_click: { mode: 'host' | 'guest'; code: string; network: string } | null
  resume_error?: string | null
}
export type Device = { id: string; hostname: string; ip: string; latency: number; connection: 'direct' | 'relay' | 'server' | 'local'; rx: number; tx: number; local: boolean }

function integer(value: unknown): number { const result = Number(value ?? 0); return Number.isFinite(result) ? result : 0 }
function obj(value: unknown): Record<string, unknown> { return typeof value === 'object' && value !== null ? value as Record<string, unknown> : {} }
function ipText(value: unknown): string {
  const address = obj(value).address
  const raw = integer(obj(address).addr ?? address)
  if (!raw) return '--'
  return [24, 16, 8, 0].map(shift => (raw >>> shift) & 255).join('.')
}
function latency(source: Record<string, unknown>, ms: string[], us: string[]): number {
  for (const key of ms) if (integer(source[key]) > 0) return integer(source[key])
  for (const key of us) if (integer(source[key]) > 0) return Math.max(1, Math.floor(integer(source[key]) / 1000))
  return 0
}

export function devices(info?: Instance): Device[] {
  if (!info) return []
  const result: Device[] = []
  const local = obj(info.my_node_info)
  const localPeer = String(local.peer_id ?? '')
  if (Object.keys(local).length) result.push({ id: localPeer || 'local', hostname: String(local.hostname || '本机'), ip: ipText(local.virtual_ipv4), latency: 0, connection: 'local', rx: 0, tx: 0, local: true })
  const peers = new Map((info.peers ?? []).map(peer => [String(peer.peer_id ?? ''), peer]))
  for (const route of info.routes ?? []) {
    const id = String(route.peer_id ?? '')
    if (!id || id === '-1' || id === localPeer) continue
    const peer = peers.get(id)
    const connections = Array.isArray(peer?.conns) ? peer.conns as Record<string, unknown>[] : []
    const totals = { rx: 0, tx: 0 }
    let connectionLatency = 0
    for (const connection of connections) {
      if (connection.is_closed === true) continue
      const tunnel = obj(connection.tunnel)
      const stats = Object.keys(obj(connection.stats)).length ? obj(connection.stats) : Object.keys(obj(connection.conn_stats)).length ? obj(connection.conn_stats) : obj(tunnel.stats)
      const rx = integer(stats.rx_bytes ?? connection.rx_bytes)
      const tx = integer(stats.tx_bytes ?? connection.tx_bytes)
      totals.rx += rx
      totals.tx += tx
      const value = latency(stats, ['latency_ms', 'latency', 'rtt_ms'], ['latency_us', 'rtt_us']) || latency(connection, ['latency_ms', 'latency', 'rtt_ms'], ['latency_us', 'rtt_us'])
      if (value > 0 && (!connectionLatency || value < connectionLatency)) connectionLatency = value
    }
    const routeLatency = latency(route, ['path_latency', 'path_latency_latency_first', 'latency_ms', 'latency'], ['path_latency_us', 'path_latency_latency_first_us', 'latency_us'])
    const publicServer = Boolean(obj(route.feature_flag).is_public_server)
    result.push({ id, hostname: String(route.hostname || 'peer-' + id), ip: ipText(route.ipv4_addr),
      latency: routeLatency || connectionLatency || latency(obj(peer), ['latency_ms', 'latency'], ['latency_us']),
      connection: publicServer ? 'server' : peer ? 'direct' : 'relay', rx: totals.rx, tx: totals.tx, local: false })
  }
  return result
}

export function formatSpeed(value: number): string {
  if (value >= 1_000_000) return (value / 1_000_000).toFixed(1) + ' MB/s'
  if (value >= 1_000) return (value / 1_000).toFixed(1) + ' KB/s'
  return Math.max(0, Math.round(value)) + ' B/s'
}

export const demoSnapshot: Snapshot = {
  core_available: false, data_directory: '', autostart: false, auto_reconnect: false, one_click: null,
  service: { installed: false, running: false, state: '未启用' },
  device_icons: {},
  favorites: [{ name: '默认入口', url: 'tcp://225284.xyz:11010' }],
  profiles: [{ instance_name: 'preview', network_label: '我的内网', network_name: 'kotier-home', network_secret: '', hostname: 'DESKTOP-KOTIER', dhcp: true,
    servers: ['tcp://225284.xyz:11010'], listen_addresses: ['tcp://0.0.0.0:11010', 'udp://0.0.0.0:11010'] }],
  runtime: {},
}
