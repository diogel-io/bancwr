<script setup lang="ts">
import { useFetch, computed } from '#imports'
import type { Metrics } from '#shared/types/bunker'
import { isForbidden } from '~/utils/access'

// Administrators only: the dashboard renders this for them alone (#26). With several bunkers (#151)
// each bunker the member administers is shown under its label, read from that bunker; one that
// doesn't answer is shown as unreachable, and the others still show theirs.
const { bunkers, several, ensure, base } = useBunkers()
await ensure()
const requestFetch = useRequestFetch()

const { data: metrics, error } = await useFetch<Metrics>('/api/bunker/metrics', { key: 'bunker-metrics', immediate: !several.value })

/** One bunker's metrics, or why it has none: it didn't answer, or refused (its role there changed). */
interface BunkerMetrics { id: string, label: string, metrics?: Metrics, problem?: 'unreachable' | 'forbidden' }
const { data: each } = await useAsyncData<BunkerMetrics[]>('bunker-metrics-each', () => Promise.all(
  bunkers.value.filter(b => b.role === 'administrator').map(async (b): Promise<BunkerMetrics> => {
    if (b.status === 'unreachable') return { id: b.id, label: b.label, problem: 'unreachable' }
    try {
      return { id: b.id, label: b.label, metrics: await requestFetch<Metrics>(`${base(b.id)}/metrics`) }
    } catch (failure) {
      return { id: b.id, label: b.label, problem: isForbidden(failure) ? 'forbidden' : 'unreachable' }
    }
  })
), { default: () => [], immediate: several.value })

/** The cards for one bunker's metrics; zero until it answers. */
function cardsOf(metrics: Metrics | undefined | null) {
  return [
    {
      label: 'Total Signatures',
      icon: 'i-lucide-signature',
      // The dashboard used to show logs.length here, which is capped at the 100 rows the logs
      // endpoint returns and so understated the real total once a bunker passed 100 signings.
      value: metrics?.total_signatures ?? 0
    },
    {
      label: 'NIP-46 Connections',
      icon: 'i-lucide-plug',
      value: metrics?.nip46_connections ?? 0
    },
    {
      label: 'HTTP Requests',
      icon: 'i-lucide-activity',
      value: metrics?.http_requests ?? 0
    },
    {
      // Since the bunker started (#101): a rising number means an app is pushing past its limit.
      label: 'Requests refused (rate limit)',
      icon: 'i-lucide-gauge',
      value: metrics?.nip46_rate_limited ?? 0
    },
    {
      // Requests held for an administrator's approval right now (#102).
      label: 'Waiting for approval',
      icon: 'i-lucide-shield-check',
      value: metrics?.approvals_pending ?? 0
    }
  ]
}
const cards = computed(() => cardsOf(metrics.value))
</script>

<template>
  <div
    v-if="several"
    class="space-y-6"
    data-testid="bunker-metrics"
  >
    <section
      v-for="bunker in each"
      :key="bunker.id"
      class="space-y-3"
      :data-bunker="bunker.id"
    >
      <h3 class="font-semibold">
        {{ bunker.label }}
      </h3>
      <p
        v-if="bunker.problem === 'unreachable'"
        class="flex items-center gap-2 text-sm text-error"
        data-testid="bunker-metrics-unreachable"
      >
        <UIcon
          name="i-lucide-unplug"
          class="size-4 shrink-0"
        />
        Unreachable: this bunker didn't answer. The others keep working.
      </p>
      <p
        v-else-if="bunker.problem === 'forbidden'"
        class="text-sm text-muted"
        data-testid="bunker-metrics-forbidden"
      >
        Your role on this bunker no longer allows its metrics.
      </p>
      <div
        v-else
        class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-4"
      >
        <UCard
          v-for="card in cardsOf(bunker.metrics)"
          :key="card.label"
        >
          <div class="flex items-center gap-3">
            <UIcon
              :name="card.icon"
              class="size-5 shrink-0 text-primary"
            />
            <div class="min-w-0">
              <p class="text-2xl font-bold tabular-nums">
                {{ card.value }}
              </p>
              <p class="text-sm text-muted truncate">
                {{ card.label }}
              </p>
            </div>
          </div>
        </UCard>
      </div>
    </section>
  </div>
  <ForbiddenNotice v-else-if="isForbidden(error)" />
  <div
    v-else
    class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-4"
  >
    <UCard
      v-for="card in cards"
      :key="card.label"
    >
      <div class="flex items-center gap-3">
        <UIcon
          :name="card.icon"
          class="size-5 shrink-0 text-primary"
        />
        <div class="min-w-0">
          <p class="text-2xl font-bold tabular-nums">
            {{ card.value }}
          </p>
          <p class="text-sm text-muted truncate">
            {{ card.label }}
          </p>
        </div>
      </div>
    </UCard>
  </div>
</template>
