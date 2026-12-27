<script setup lang="ts">
defineProps<{ label: string; checked: boolean; pending?: boolean; disabled?: boolean }>()
const emit = defineEmits<{ toggle: [] }>()
</script>

<template>
  <button type="button" class="toggle-switch" role="switch"
    :aria-label="label" :aria-checked="checked" :aria-busy="!!pending"
    :disabled="disabled || pending" @click.stop="emit('toggle')">
    <span aria-hidden="true"></span>
  </button>
</template>

<style scoped>
.toggle-switch {
  flex: 0 0 40px;
  width: 40px;
  height: 23px;
  padding: 3px;
  border-radius: 20px;
  background: var(--switch-track);
  transition: background-color .16s;
}
.toggle-switch[aria-checked="true"] { background: var(--primary); }
.toggle-switch[aria-busy="true"] { cursor: progress; opacity: 1; }
.toggle-switch span {
  display: block;
  width: 17px;
  height: 17px;
  background: white;
  border-radius: 50%;
  box-shadow: 0 1px 3px #0a1a4133;
  transition: transform .16s ease-out;
}
.toggle-switch[aria-checked="true"] span { transform: translateX(17px); }
</style>
