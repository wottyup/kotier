<script setup lang="ts">
import { computed } from 'vue'
import { Activity, ArrowDownToLine, ArrowUpFromLine } from '@lucide/vue'
import { formatSpeed } from '../model'

const props = defineProps<{ available: boolean; latency: number; download: number; upload: number }>()
const metrics = computed(() => [
  { label: '网络延迟', icon: Activity, reading: props.latency ? props.latency + ' ms' : '', tone: 'blue' },
  { label: '下载速率', icon: ArrowDownToLine, reading: props.available ? formatSpeed(props.download) : '', tone: 'green' },
  { label: '上传速率', icon: ArrowUpFromLine, reading: props.available ? formatSpeed(props.upload) : '', tone: 'amber' },
].map(({ reading, ...metric }) => {
  const [value, unit] = reading.split(' ')
  return { ...metric, value: value || '—', unit }
}))
</script>

<template>
  <section class="traffic-overview" aria-label="所有网络的实时指标">
    <dl class="readings">
      <div v-for="metric in metrics" :key="metric.label" :class="['reading', metric.tone]">
        <dt><component :is="metric.icon" :size="17" :stroke-width="2.25" />{{ metric.label }}</dt>
        <dd>{{ metric.value }}<span v-if="metric.unit">{{ metric.unit }}</span></dd>
      </div>
    </dl>
    <div class="network-art" aria-hidden="true"><img src="/kotier-network.webp" alt="" width="520" height="371" /></div>
  </section>
</template>
