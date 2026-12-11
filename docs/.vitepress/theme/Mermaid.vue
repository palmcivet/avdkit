<script setup lang="ts">
import { onMounted, ref, useId, watch } from 'vue';
import { useData } from 'vitepress';

const props = defineProps<{
  code: string;
}>();

const { isDark } = useData();
const id = useId();
const svg = ref('');

async function renderDiagram() {
  const mermaid = (await import('mermaid')).default;
  mermaid.initialize({
    startOnLoad: false,
    theme: isDark.value ? 'dark' : 'default',
  });
  const { svg: rendered } = await mermaid.render(
    `mermaid-${id.replace(/[^a-zA-Z0-9_-]/g, '')}`,
    decodeURIComponent(props.code)
  );
  svg.value = rendered;
}

onMounted(renderDiagram);
watch(isDark, renderDiagram);
</script>

<template>
  <div class="mermaid-diagram" v-html="svg" />
</template>

<style scoped>
.mermaid-diagram {
  display: flex;
  justify-content: center;
  margin: 16px 0;
  overflow-x: auto;
}
</style>
