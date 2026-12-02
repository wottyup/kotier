<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, useId, watch } from 'vue'
import { ChevronDown, Check } from '@lucide/vue'

export type SelectOption = { label: string; value: string }

const props = withDefaults(defineProps<{
  modelValue: string
  options: SelectOption[]
  placeholder?: string
  disabled?: boolean
  label: string
}>(), { placeholder: '请选择', disabled: false })
const emit = defineEmits<{ 'update:modelValue': [value: string] }>()

const root = ref<HTMLElement | null>(null)
const trigger = ref<HTMLButtonElement | null>(null)
const menu = ref<HTMLElement | null>(null)
const open = ref(false)
const activeIndex = ref(-1)
const menuStyle = ref<Record<string, string>>({})
const listId = `kotier-select-${useId()}`
const selected = computed(() => props.options.find(option => option.value === props.modelValue))
let typeahead = ''
let typeaheadTimer: ReturnType<typeof setTimeout> | undefined

function updatePosition() {
  const rect = trigger.value?.getBoundingClientRect()
  if (!rect) return
  const gap = 5
  const viewportPadding = 8
  const below = Math.max(0, window.innerHeight - rect.bottom - gap - viewportPadding)
  const above = Math.max(0, rect.top - gap - viewportPadding)
  const placeAbove = below < 170 && above > below
  const available = Math.max(80, Math.min(300, placeAbove ? above : below))
  menuStyle.value = {
    left: `${Math.max(viewportPadding, Math.min(rect.left, window.innerWidth - rect.width - viewportPadding))}px`,
    width: `${rect.width}px`,
    maxHeight: `${available}px`,
    ...(placeAbove ? { bottom: `${window.innerHeight - rect.top + gap}px` } : { top: `${rect.bottom + gap}px` }),
  }
}

async function showMenu() {
  if (props.disabled || open.value || !props.options.length) return
  activeIndex.value = props.options.findIndex(option => option.value === props.modelValue)
  open.value = true
  await nextTick()
  updatePosition()
  menu.value?.querySelector<HTMLElement>(`[data-option-index="${activeIndex.value}"]`)?.scrollIntoView({ block: 'nearest' })
}

function hideMenu() { open.value = false }
function moveActive(delta: number) {
  const count = props.options.length
  if (!count) return
  activeIndex.value = (activeIndex.value + delta + count) % count
  nextTick(() => menu.value?.querySelector<HTMLElement>(`[data-option-index="${activeIndex.value}"]`)?.scrollIntoView({ block: 'nearest' }))
}
function choose(option: SelectOption) {
  emit('update:modelValue', option.value)
  hideMenu()
}
function onKeydown(event: KeyboardEvent) {
  if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    event.preventDefault()
    const delta = event.key === 'ArrowDown' ? 1 : -1
    if (!open.value) void showMenu().then(() => moveActive(delta))
    else moveActive(delta)
    return
  }
  if (event.key === 'Enter' || event.key === ' ') {
    event.preventDefault()
    if (!open.value) void showMenu()
    else if (props.options[activeIndex.value]) choose(props.options[activeIndex.value])
    return
  }
  if (event.key === 'Escape') {
    if (open.value) { event.preventDefault(); hideMenu() }
    return
  }
  if (event.key === 'Home' || event.key === 'End') {
    if (!open.value || !props.options.length) return
    event.preventDefault()
    activeIndex.value = event.key === 'Home' ? 0 : props.options.length - 1
    nextTick(() => menu.value?.querySelector<HTMLElement>(`[data-option-index="${activeIndex.value}"]`)?.scrollIntoView({ block: 'nearest' }))
    return
  }
  if (event.key.length === 1 && !event.altKey && !event.ctrlKey && !event.metaKey) {
    typeahead += event.key.toLocaleLowerCase()
    if (typeaheadTimer) clearTimeout(typeaheadTimer)
    typeaheadTimer = setTimeout(() => { typeahead = '' }, 700)
    const offset = activeIndex.value < 0 ? 0 : (activeIndex.value + 1) % props.options.length
    const matchOffset = [...props.options.slice(offset), ...props.options.slice(0, offset)]
      .findIndex(option => option.label.toLocaleLowerCase().startsWith(typeahead))
    if (matchOffset >= 0) {
      const matchIndex = (offset + matchOffset) % props.options.length
      activeIndex.value = matchIndex
      if (open.value) nextTick(() => menu.value?.querySelector<HTMLElement>(`[data-option-index="${activeIndex.value}"]`)?.scrollIntoView({ block: 'nearest' }))
      else choose(props.options[matchIndex])
    }
  }
}
function onOutsidePointer(event: PointerEvent) {
  const target = event.target
  if (target instanceof Node && !root.value?.contains(target) && !menu.value?.contains(target)) hideMenu()
}
function onViewportChange() { if (open.value) updatePosition() }

watch(() => props.options.length, () => {
  if (activeIndex.value >= props.options.length) activeIndex.value = props.options.length - 1
})
onMounted(() => {
  document.addEventListener('pointerdown', onOutsidePointer)
  window.addEventListener('resize', onViewportChange)
  window.addEventListener('scroll', onViewportChange, true)
})
onBeforeUnmount(() => {
  document.removeEventListener('pointerdown', onOutsidePointer)
  window.removeEventListener('resize', onViewportChange)
  window.removeEventListener('scroll', onViewportChange, true)
  if (typeaheadTimer) clearTimeout(typeaheadTimer)
})
</script>

<template>
  <div ref="root" class="styled-select" :class="{ 'is-open': open, 'is-disabled': disabled }">
    <button
      ref="trigger"
      type="button"
      class="styled-select-trigger"
      role="combobox"
      aria-haspopup="listbox"
      :aria-label="label"
      :aria-expanded="open"
      :aria-controls="listId"
      :aria-activedescendant="open && activeIndex >= 0 ? `${listId}-option-${activeIndex}` : undefined"
      :disabled="disabled"
      @click="open ? hideMenu() : showMenu()"
      @keydown="onKeydown"
    >
      <span class="styled-select-value" :class="{ placeholder: !selected }">{{ selected?.label || placeholder }}</span>
      <ChevronDown :size="16" class="styled-select-chevron" aria-hidden="true" />
    </button>

    <Teleport to="body">
      <div
        v-if="open"
        :id="listId"
        ref="menu"
        class="styled-select-menu"
        role="listbox"
        :aria-label="label"
        :style="menuStyle"
        @keydown="onKeydown"
      >
        <button
          v-for="(option, index) in options"
          :id="`${listId}-option-${index}`"
          :key="option.value"
          type="button"
          role="option"
          class="styled-select-option"
          :class="{ active: activeIndex === index, selected: modelValue === option.value }"
          :data-option-index="index"
          :aria-selected="modelValue === option.value"
          tabindex="-1"
          @mouseenter="activeIndex = index"
          @click="choose(option)"
        >
          <span>{{ option.label }}</span>
          <Check v-if="modelValue === option.value" :size="15" aria-hidden="true" />
        </button>
      </div>
    </Teleport>
  </div>
</template>
