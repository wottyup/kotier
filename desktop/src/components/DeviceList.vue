<script setup lang="ts">
import { Copy, Pencil } from '@lucide/vue'
import DeviceIcon from './DeviceIcon.vue'
import type { Device } from '../model'

type Row = Device & { instance: string; network?: string }

defineProps<{
  rows: Row[]
  dark: boolean
  iconType: (instance: string, id: string) => string
  showNetwork?: boolean
}>()
const emit = defineEmits<{
  edit: [instance: string, device: Device]
  copy: [ip: string]
}>()
const connectionLabels = { local: '本机', direct: '直连', relay: '中继', server: '服务器' }
</script>

<template>
  <div class="device-table" role="table" aria-label="内网设备">
    <div class="device-row table-label" role="row">
      <span role="columnheader">设备名称</span><span role="columnheader">连接方式</span>
      <span role="columnheader">虚拟 IP</span><span role="columnheader">延迟</span>
    </div>
    <div v-for="device in rows" :key="device.instance + ':' + device.id" class="device-row" role="row">
      <div class="identity" role="cell">
        <button class="device-mark" :aria-label="'修改 ' + device.hostname + ' 的设备图标'" title="修改设备图标" @click="emit('edit', device.instance, device)">
          <DeviceIcon :type="iconType(device.instance, device.id)" :dark="dark" :size="18" />
          <Pencil class="icon-edit" :size="11" />
        </button>
        <span class="identity-text">
          <strong class="truncate" :title="device.hostname">{{ device.hostname }}</strong>
          <small v-if="showNetwork" class="truncate">{{ device.network }}</small>
        </span>
      </div>
      <span role="cell" :class="['link-kind', device.connection]">{{ connectionLabels[device.connection] }}</span>
      <div role="cell" class="ip-cell">
        <span class="mono">{{ device.ip === '--' ? '—' : device.ip }}</span>
        <button class="icon-button" title="复制 IP" :aria-label="'复制 ' + device.hostname + ' 的 IP'" :disabled="device.ip === '--'" @click="emit('copy', device.ip)"><Copy :size="15" /></button>
      </div>
      <span class="latency" role="cell">{{ device.latency ? device.latency + ' ms' : '—' }}</span>
    </div>
  </div>
</template>
