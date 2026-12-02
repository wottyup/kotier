<script setup lang="ts">
import { nextTick, ref, useId } from 'vue'

export interface SidebarItem {
  id: string
  title: string
}

const props = withDefaults(defineProps<{
  items: SidebarItem[]
  activeId: string
  ariaLabel?: string
  side?: 'left' | 'right'
}>(), {
  ariaLabel: '侧边栏导航',
  side: 'right',
})

const emit = defineEmits<{
  'update:activeId': [id: string]
}>()

const root = ref<HTMLElement | null>(null)
const panelId = useId()

function activate(id: string) {
  if (id !== props.activeId) emit('update:activeId', id)
}

async function onKeydown(event: KeyboardEvent, index: number) {
  const count = props.items.length
  if (!count) return

  let nextIndex = index
  if (event.key === 'ArrowDown') nextIndex = (index + 1) % count
  else if (event.key === 'ArrowUp') nextIndex = (index - 1 + count) % count
  else if (event.key === 'Home') nextIndex = 0
  else if (event.key === 'End') nextIndex = count - 1
  else return

  event.preventDefault()
  activate(props.items[nextIndex].id)
  await nextTick()
  root.value?.querySelector<HTMLButtonElement>('[data-sidebar-index="' + nextIndex + '"]')?.focus()
}
</script>

<template>
  <div ref="root" class="curve-sidebar" :class="'curve-sidebar--' + side">
    <nav class="curve-sidebar__rail" :aria-label="ariaLabel">
      <div class="curve-sidebar__brand"><slot name="brand">NAVIGATION</slot></div>
      <div class="curve-sidebar__items" role="tablist" aria-orientation="vertical" :aria-label="ariaLabel">
        <div
          v-for="(item, index) in items"
          :key="item.id"
          class="curve-sidebar__item"
          :class="{ 'curve-sidebar__item--active': item.id === activeId }"
        >
          <button
            type="button"
            role="tab"
            class="curve-sidebar__button"
            :aria-label="item.title"
            :aria-selected="item.id === activeId"
            :aria-controls="panelId"
            :tabindex="item.id === activeId ? 0 : -1"
            :data-sidebar-index="index"
            @click="activate(item.id)"
            @keydown="onKeydown($event, index)"
          >
            <span class="curve-sidebar__icon" aria-hidden="true">
              <slot name="icon" :item="item">
                <svg viewBox="0 0 20 20" fill="none">
                  <rect x="3.5" y="3.5" width="13" height="13" rx="3" stroke="currentColor" stroke-width="1.5" />
                  <path d="M7 10h6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
                </svg>
              </slot>
            </span>
            <span class="curve-sidebar__title">{{ item.title }}</span>
          </button>
        </div>
      </div>
      <div class="curve-sidebar__foot"><slot name="foot"></slot></div>
    </nav>
    <div :id="panelId" class="curve-sidebar__panel" role="tabpanel" :aria-label="items.find(item => item.id === activeId)?.title ?? '内容'">
      <slot :active-id="activeId" :active-item="items.find(item => item.id === activeId)"></slot>
    </div>
  </div>
</template>

<style scoped>
.curve-sidebar {
  --csb-rail: #101114;
  --csb-surface: #303236;
  --csb-active: var(--csb-surface);
  --csb-text: #f3f4f6;
  --csb-muted: #a8aaae;
  --csb-hover: #202328;
  --csb-focus: #83b7ff;
  --csb-curve: 14px;
  --csb-width: 202px;
  display: flex;
  width: 100%;
  min-width: 0;
  min-height: 320px;
  color: var(--csb-text);
  background: var(--csb-rail);
  font-family: system-ui, -apple-system, 'Segoe UI', sans-serif;
}
.curve-sidebar *, .curve-sidebar *::before, .curve-sidebar *::after { box-sizing: border-box; }
.curve-sidebar__rail { display: flex; flex-direction: column; flex: 0 0 var(--csb-width); width: var(--csb-width); min-width: 0; padding: 22px 0 17px 13px; }
.curve-sidebar__brand { min-height: 37px; padding: 2px 13px; color: var(--csb-muted); font: 600 10px/1.5 'DM Mono', Consolas, monospace; letter-spacing: .12em; }
.curve-sidebar__items { display: flex; flex-direction: column; gap: 5px; padding-top: 11px; }
.curve-sidebar__item { position: relative; z-index: 0; height: 45px; border-radius: 9px 0 0 9px; transition: background-color .16s ease; }
.curve-sidebar__item:not(.curve-sidebar__item--active):hover { --csb-item-fill: var(--csb-hover); z-index: 1; background: var(--csb-hover); }
.curve-sidebar__item--active { --csb-item-fill: var(--csb-active); z-index: 2; background: var(--csb-active); }
.curve-sidebar__item:is(.curve-sidebar__item--active, :hover)::before,
.curve-sidebar__item:is(.curve-sidebar__item--active, :hover)::after { position: absolute; right: 0; width: var(--csb-curve); height: var(--csb-curve); content: ''; pointer-events: none; }
.curve-sidebar__item:is(.curve-sidebar__item--active, :hover)::before { top: calc(-1 * var(--csb-curve)); background: radial-gradient(circle at top left, transparent calc(var(--csb-curve) - .5px), var(--csb-item-fill) var(--csb-curve)); }
.curve-sidebar__item:is(.curve-sidebar__item--active, :hover)::after { bottom: calc(-1 * var(--csb-curve)); background: radial-gradient(circle at bottom left, transparent calc(var(--csb-curve) - .5px), var(--csb-item-fill) var(--csb-curve)); }
.curve-sidebar__button { display: flex; align-items: center; gap: 11px; width: 100%; height: 100%; min-width: 0; padding: 0 12px; border: 0; border-radius: inherit; color: var(--csb-muted); background: transparent; cursor: pointer; text-align: left; }
.curve-sidebar__item--active .curve-sidebar__button { color: var(--csb-text); }
.curve-sidebar__button:focus-visible { outline: 2px solid var(--csb-focus); outline-offset: -4px; }
.curve-sidebar__icon { display: grid; place-items: center; flex: 0 0 18px; width: 18px; height: 18px; }
.curve-sidebar__icon :deep(svg), .curve-sidebar__icon :deep(img) { display: block; width: 18px; height: 18px; object-fit: contain; }
.curve-sidebar__title { overflow: hidden; min-width: 0; white-space: nowrap; text-overflow: ellipsis; font-size: 12px; font-weight: 500; }
.curve-sidebar__foot { margin-top: auto; padding: 14px 13px 0; color: var(--csb-muted); font-size: 11px; }
.curve-sidebar__panel { flex: 1 1 auto; min-width: 0; padding: 27px; background: var(--csb-surface); }
.curve-sidebar--left { flex-direction: row-reverse; }
.curve-sidebar--left .curve-sidebar__rail { padding: 22px 13px 17px 0; }
.curve-sidebar--left .curve-sidebar__item { border-radius: 0 9px 9px 0; }
.curve-sidebar--left .curve-sidebar__item:is(.curve-sidebar__item--active, :hover)::before,
.curve-sidebar--left .curve-sidebar__item:is(.curve-sidebar__item--active, :hover)::after { right: auto; left: 0; }
.curve-sidebar--left .curve-sidebar__item:is(.curve-sidebar__item--active, :hover)::before { background: radial-gradient(circle at top right, transparent calc(var(--csb-curve) - .5px), var(--csb-item-fill) var(--csb-curve)); }
.curve-sidebar--left .curve-sidebar__item:is(.curve-sidebar__item--active, :hover)::after { background: radial-gradient(circle at bottom right, transparent calc(var(--csb-curve) - .5px), var(--csb-item-fill) var(--csb-curve)); }
@media (max-width: 560px) {
  .curve-sidebar { --csb-width: 143px; min-height: 340px; }
  .curve-sidebar__rail { padding-left: 7px; }
  .curve-sidebar--left .curve-sidebar__rail { padding-right: 7px; padding-left: 0; }
  .curve-sidebar__button { gap: 7px; padding: 0 8px; }
  .curve-sidebar__title { font-size: 11px; }
  .curve-sidebar__panel { padding: 18px; }
}
@media (prefers-reduced-motion: reduce) { .curve-sidebar__item { transition: none; } }
</style>
