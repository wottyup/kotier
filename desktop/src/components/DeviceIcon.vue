<script setup lang="ts">
import { computed } from 'vue'
import { Wifi } from '@lucide/vue'

const props = withDefaults(defineProps<{ type: string; size?: number; dark?: boolean }>(), { dark: false })
const icons: Record<string, { light: string; dark: string }> = {
  phone: { light: '/device-icons/phone_b.png', dark: '/device-icons/phone_w.png' },
  desktop: { light: '/device-icons/computer_b.png', dark: '/device-icons/computer_w.png' },
  laptop: { light: '/device-icons/laptop_b.png', dark: '/device-icons/laptop_w.png' },
  server: { light: '/device-icons/server_b.png', dark: '/device-icons/server_w.png' },
  nas: { light: '/device-icons/nas_b.png', dark: '/device-icons/nas_w.png' },
}
const icon = computed(() => icons[props.type])
const iconSource = computed(() => icon.value ? (props.dark ? icon.value.dark : icon.value.light) : '')
</script>

<template>
  <img v-if="icon" class="device-type-image" :src="iconSource" :width="size || 18" :height="size || 18" alt="" aria-hidden="true" />
  <Wifi v-else :size="size || 18" :color="dark ? '#fff' : undefined" aria-hidden="true" />
</template>
