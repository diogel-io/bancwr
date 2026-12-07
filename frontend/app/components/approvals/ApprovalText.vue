<script setup lang="ts">
// Text from a held request (#156), as plain text with every hidden or direction-changing character
// shown as a marker such as [U+202E], so it can't change how the rest reads. Never rendered as HTML.
import { revealHidden } from '~/utils/hidden-characters'

const props = defineProps<{ text: string }>()
const segments = computed(() => revealHidden(props.text))
</script>

<template>
  <span><template
    v-for="(segment, i) in segments"
    :key="i"
  ><span
    v-if="'codePoint' in segment"
    class="mx-px rounded bg-warning/20 px-0.5 font-mono text-xs text-warning"
    :title="segment.name"
    :aria-label="`${segment.name} (${segment.label})`"
    data-testid="hidden-character"
  >[{{ segment.label }}]</span><template v-else>{{ segment.text }}</template></template></span>
</template>
