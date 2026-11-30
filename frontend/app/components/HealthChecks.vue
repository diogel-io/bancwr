<script setup lang="ts">
// Each health check and what needs attention (#28), for the navbar popover and the dashboard card.
import type { CheckStatus, HealthCheck } from '#shared/types/bunker'
import { relayState, type RelayTone } from '~/utils/relay-health'

defineProps<{ checks: HealthCheck[] }>()

const NAMES: Record<string, string> = { signer: 'Signer', database: 'Database', relays: 'Relays', administrator: 'Administrator', bunker: 'Bunker' }
const BADGES: Record<CheckStatus, { label: string, color: 'success' | 'warning' | 'error' | 'neutral' }> = {
  pass: { label: 'OK', color: 'success' },
  warn: { label: 'Needs attention', color: 'warning' },
  fail: { label: 'Failing', color: 'error' },
  disabled: { label: 'Off', color: 'neutral' }
}
// Each relay (#157): connected and delivering, connected but not delivering, or not connected.
const TONES: Record<RelayTone, { icon: string, colour: string }> = {
  ok: { icon: 'i-lucide-check', colour: 'text-success' },
  quiet: { icon: 'i-lucide-circle-alert', colour: 'text-warning' },
  down: { icon: 'i-lucide-x', colour: 'text-error' }
}
</script>

<template>
  <ul
    data-testid="health-checks"
    class="space-y-3"
  >
    <li
      v-for="check in checks"
      :key="check.name"
      :data-check="check.name"
      class="space-y-1"
    >
      <div class="flex items-center justify-between gap-3">
        <span class="text-sm font-medium">{{ NAMES[check.name] ?? check.name }}</span>
        <UBadge
          :color="BADGES[check.status]?.color ?? 'neutral'"
          variant="subtle"
          size="sm"
        >
          {{ BADGES[check.status]?.label ?? check.status }}
        </UBadge>
      </div>
      <p class="text-xs text-muted break-words">
        {{ check.detail }}
      </p>
      <ul
        v-if="check.relays?.length"
        class="text-xs space-y-0.5"
      >
        <li
          v-for="relay in check.relays"
          :key="relay.url"
          class="flex items-center gap-2"
          :data-relay-tone="relayState(relay).tone"
          :title="relayState(relay).lastCheck || undefined"
        >
          <UIcon
            :name="TONES[relayState(relay).tone].icon"
            :class="TONES[relayState(relay).tone].colour"
            class="size-3.5 shrink-0"
            aria-hidden="true"
          />
          <span class="font-mono break-all">{{ relay.url }}</span>
          <span class="text-muted">{{ relayState(relay).label }}</span>
        </li>
      </ul>
    </li>
  </ul>
</template>
