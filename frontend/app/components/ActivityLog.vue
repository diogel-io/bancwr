<script setup lang="ts">
import { useFetch, computed } from '#imports'
import type { TableColumn } from '@nuxt/ui'
import { npubEncode } from 'nostr-tools/nip19'
import type { LogEntry } from '#shared/types/bunker'
import type { OnBunker } from '~/composables/useBunkers'

const props = withDefaults(defineProps<{
  /** With several bunkers (#151), rows merged from several carry their bunker. */
  rows?: OnBunker<LogEntry>[]
  /** The bunker every row is from, when they are one bunker's (#151). */
  bunker?: string
}>(), {
  rows: () => [],
  bunker: undefined
})

const { data: logs } = await useFetch<LogEntry[]>('/api/bunker/logs', {
  immediate: !props.rows
})

const displayLogs = computed<OnBunker<LogEntry>[]>(() => props.rows || logs.value || [])

// Columns follow LogEntry. There is no status column: the backend logs successful signatures only.
// Member is whom the signature was for; App is the key that asked (diogel-io/workspace#38). Signed
// as names the identity (#103), only once the bunker has more than one, retired ones included (#146).
// A signature an administrator's edit in the console asked for (#150) shows Console as its app.
// With several bunkers (#151), rows from several name their bunker, and each identity is looked up
// on its own bunker, as every bunker has its own primary.
const { list: identities, several } = useIdentities({ retired: true })
const { several: severalBunkers, label: bunkerLabel } = useBunkers()
const showsBunker = computed(() => severalBunkers.value && displayLogs.value.some(row => row.bunker))
const columns = computed<TableColumn<OnBunker<LogEntry>>[]>(() => [
  { accessorKey: 'timestamp', header: 'Timestamp' },
  { accessorKey: 'event_kind', header: 'Event Kind' },
  { id: 'member', header: 'Member' },
  ...(showsBunker.value ? [{ id: 'bunker', header: 'Bunker' }] : []),
  ...(several.value ? [{ id: 'identity', header: 'Signed as' }] : []),
  { accessorKey: 'pubkey', header: 'App' }
])

/** The identity a row was signed as, on its own bunker, or a short key when it is not listed. */
function identityLabel(row: OnBunker<LogEntry>): string {
  const bunker = row.bunker ?? props.bunker
  const onBunker = identities.value.filter(i => !bunker || !i.bunker || i.bunker === bunker)
  if (!row.identity_pubkey) return onBunker.find(i => i.is_primary)?.label ?? 'Primary'
  return onBunker.find(i => i.pubkey === row.identity_pubkey)?.label ?? `${row.identity_pubkey.slice(0, 8)}…`
}

const formatDate = (date: string) => {
  return new Date(date).toLocaleString()
}

/** A hex key as its npub; anything that is not a hex key as it is. */
const npubOf = (hex: string) => {
  try {
    return npubEncode(hex)
  } catch {
    return hex
  }
}

/** Shortened as connected apps show it. */
const shortNpub = (hex: string) => {
  const npub = npubOf(hex)
  return npub === hex ? hex : `${npub.slice(0, 14)}…`
}

const member = (log: LogEntry) => {
  if (log.member_name) return log.member_name
  if (log.member_pubkey) return shortNpub(log.member_pubkey)
  return 'Unknown'
}
</script>

<template>
  <UTable
    :data="displayLogs"
    :columns="columns"
  >
    <template #timestamp-cell="{ row }">
      {{ formatDate(row.original.timestamp) }}
    </template>
    <template #identity-cell="{ row }">
      <span data-testid="log-identity">{{ identityLabel(row.original) }}</span>
    </template>
    <template #bunker-cell="{ row }">
      <span data-testid="log-bunker">{{ bunkerLabel(row.original.bunker) }}</span>
    </template>
    <template #member-cell="{ row }">
      <span :title="row.original.member_pubkey ? npubOf(row.original.member_pubkey) : undefined">
        {{ member(row.original) }}
      </span>
    </template>
    <template #pubkey-cell="{ row }">
      <span
        v-if="row.original.origin === 'console'"
        data-testid="log-console"
      >Console</span>
      <span
        v-else
        class="font-mono"
        :title="npubOf(row.original.pubkey)"
      >
        {{ shortNpub(row.original.pubkey) }}
      </span>
    </template>
  </UTable>
</template>
