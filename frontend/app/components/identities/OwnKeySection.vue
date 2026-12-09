<script setup lang="ts">
// The signed-in member's own key, held by the bunker (#138, member key custody ADR). The host
// operator adds it at the command line with `bunker import-key --add --owner`; it never passes
// through the browser. Only its owner uses it: they issue tokens on it below, under Sign as, decide
// the requests held on it on the Approvals page, and remove it here. Administrators see that it
// exists and whose it is, and nothing else. The member has two keys: this one, which apps sign as,
// and the one they signed in with, which never signs for an app. Shown only to a member who has one.
import type { BunkerIdentity } from '#shared/types/bunker'
import type { OnBunker } from '~/composables/useBunkers'

const emit = defineEmits<{
  /** A key was removed, and with it its apps and tokens: the page reloads its lists. */
  removed: []
}>()

const { identities, mine } = useIdentities()
const bunkers = useBunkers()
const auth = useAuth()
const signedInNpub = computed(() => auth.state.value.status === 'signed-in' ? auth.state.value.npub : '')

const removing = ref<string>()
const removed = ref<string>()
const error = ref<string>()

/** A row's key: the same public key can be on two bunkers (#151). */
const rowKey = (identity: OnBunker<BunkerIdentity>) => `${identity.bunker ?? ''}:${identity.pubkey}`

/** What removing `identity` revokes, in words. */
function revokes(identity: BunkerIdentity): string {
  const count = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`
  const connections = count(identity.usage?.connections ?? 0, 'connected app', 'connected apps')
  const tokens = count(identity.usage?.tokens ?? 0, 'unused connection token', 'unused connection tokens')
  return `${connections} and ${tokens}`
}

async function remove(identity: OnBunker<BunkerIdentity>) {
  error.value = undefined
  try {
    await $fetch(`${bunkers.base(identity.bunker)}/identities/${encodeURIComponent(identity.pubkey)}`, { method: 'DELETE' })
    removing.value = undefined
    removed.value = identity.label
    await identities.refresh()
    emit('removed')
  } catch {
    error.value = `${identity.label} could not be removed. Reload the page and try again.`
  }
}
</script>

<template>
  <UCard
    v-if="mine.length || removed"
    data-testid="own-key-section"
  >
    <template #header>
      <h2 class="font-semibold">
        My key
      </h2>
      <p class="text-sm text-muted">
        Your own Nostr key, held by this bunker. Apps you connect to it sign as you, within what you
        allow them.
      </p>
    </template>

    <UAlert
      v-if="error"
      color="error"
      variant="subtle"
      :title="error"
      class="mb-3"
      data-testid="own-key-error"
    />
    <UAlert
      v-if="removed"
      color="neutral"
      variant="subtle"
      :title="`Removed ${removed}. Its key is destroyed here, and its signatures stay in the log.`"
      class="mb-3"
      data-testid="own-key-removed"
    />

    <ul class="divide-y divide-default">
      <li
        v-for="identity in mine"
        :key="rowKey(identity)"
        class="flex flex-col gap-2 py-3"
        :data-own-key="identity.pubkey"
      >
        <div class="flex flex-col gap-2 sm:flex-row sm:items-start">
          <div class="min-w-0 flex-1 space-y-1">
            <p class="text-sm font-medium">
              {{ identity.label }}
              <UBadge
                v-if="bunkers.several.value"
                color="neutral"
                variant="outline"
                size="sm"
                class="ml-1"
                icon="i-lucide-server"
              >
                {{ bunkers.label(identity.bunker) }}
              </UBadge>
              <UBadge
                v-if="!identity.available"
                color="warning"
                variant="subtle"
                size="sm"
                class="ml-1"
                data-testid="own-key-not-loaded"
              >
                Loads when the bunker restarts
              </UBadge>
            </p>
            <p class="text-xs text-muted">
              Apps sign as
            </p>
            <code class="text-xs break-all">{{ identity.npub ?? identity.pubkey }}</code>
            <p class="text-xs text-muted">
              You sign in with
            </p>
            <code class="text-xs break-all">{{ signedInNpub }}</code>
          </div>
          <UButton
            v-if="removing !== rowKey(identity)"
            size="sm"
            color="neutral"
            variant="ghost"
            icon="i-lucide-trash-2"
            class="shrink-0"
            :aria-label="`Remove ${identity.label}`"
            data-testid="own-key-remove"
            @click="removing = rowKey(identity)"
          >
            Remove
          </UButton>
        </div>
        <div
          v-if="removing === rowKey(identity)"
          class="rounded-md border border-default p-3 text-sm"
          data-testid="own-key-remove-confirm"
        >
          <p>
            Remove {{ identity.label }} from this bunker? This revokes {{ revokes(identity) }} and
            destroys the bunker's copy of the key. Your key itself still works wherever else you
            keep it. This bunker can't hold the same key again afterwards.
          </p>
          <div class="mt-2 flex gap-2">
            <UButton
              size="sm"
              color="error"
              @click="remove(identity)"
            >
              Remove {{ identity.label }}
            </UButton>
            <UButton
              size="sm"
              color="neutral"
              variant="ghost"
              @click="removing = undefined"
            >
              Cancel
            </UButton>
          </div>
        </div>
      </li>
    </ul>

    <template
      v-if="mine.length"
      #footer
    >
      <div class="space-y-1 text-xs text-muted">
        <p>
          You have two keys here. Apps sign as your own key. You sign in to this console with the other,
          which never signs for an app, so no connection can ever sign you in.
        </p>
        <p>
          To connect an app, choose your key under Sign as below. You decide its held requests on the
          Approvals page; nobody else sees them. Administrators can see that this key exists, and the
          log of what it signed, but can't use it. Whoever runs the bunker's host can read every key it
          holds, yours included.
        </p>
      </div>
    </template>
  </UCard>
</template>
