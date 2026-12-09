<script setup lang="ts">
// The identities this bunker signs as (#103), on the Config page: each with its npub, which is
// the primary, and whether it is loaded. Administrators rename them here, create one whose key the
// bunker generates, and retire one (#146). A key never passes through the browser: creating sends
// only a label, and the response holds only the public key. The Config page is administrators'
// only, so signers see none of this. Each identity's profile, follows and relays are edited from
// here too (#150), on the same pages as the member's own, signed by the bunker as the identity.
//
// With several bunkers (#151), every bunker's identities are listed, each with its bunker's label,
// and each change goes to the bunker that holds the identity. A new identity is created on the
// bunker the administrator picks, from those they administer. With one bunker, none of this shows.
//
// A member's own key (#138) is listed with its owner and nothing else: no rename, no retire, no
// profile, follows or relays. Only its owner uses it, and they remove it under My key, on Connections.
import { npubEncode } from 'nostr-tools/nip19'
import type { BunkerIdentity, TeamMember } from '#shared/types/bunker'
import type { OnBunker } from '~/composables/useBunkers'

const { identities, list } = useIdentities()
const bunkers = useBunkers()
const { several } = bunkers

/** An identity's own Nostr account, edited as it (#150). */
const EDIT_PAGES = [
  { path: 'profile', label: 'Profile', icon: 'i-lucide-user' },
  { path: 'follows', label: 'Follows', icon: 'i-lucide-users' },
  { path: 'relays', label: 'Relays', icon: 'i-lucide-radio-tower' }
] as const
const editing = ref<string>()
const draft = ref('')
const error = ref<string>()

const newLabel = ref('')
/** The bunkers a new identity may be created on: those the member administers, the default first. */
const creatable = computed(() => bunkers.bunkers.value
  .filter(b => b.role === 'administrator')
  .sort((a, b) => Number(b.default) - Number(a.default))
  .map(b => ({ label: b.label, value: b.id })))
const newBunker = ref<string>()
watch(creatable, (now) => {
  if (!newBunker.value || !now.some(b => b.value === newBunker.value)) newBunker.value = now[0]?.value
}, { immediate: true })
const creating = ref(false)
const created = ref<string>()

const retiring = ref<string>()
const retired = ref<string>()

// The team, read only once a member's own key is listed, to name its owner (#138).
const team = useAllBunkers<TeamMember>('/team', 'identity-owners-team', { immediate: false })
const hasOwned = computed(() => list.value.some(identity => !!identity.owner))
watch(hasOwned, (owned) => {
  if (owned && team.status.value === 'idle') team.execute()
}, { immediate: true })

/** The member a member's own key belongs to (#138): their name on its bunker's team and npub, or the npub alone. */
function ownerOf(identity: OnBunker<BunkerIdentity>): string {
  const owner = identity.owner ?? ''
  let npub = owner
  try {
    npub = npubEncode(owner)
  } catch {
    // Shown as the bunker gave it.
  }
  const member = (team.data.value ?? []).find(m => m.pubkey === owner && (!m.bunker || m.bunker === identity.bunker))
  return member ? `${member.name} (${npub})` : npub
}

/** Where an identity's changes go: the bunker that holds it. */
function at(identity: OnBunker<BunkerIdentity>): string {
  return `${bunkers.base(identity.bunker)}/identities/${encodeURIComponent(identity.pubkey)}`
}

function edit(identity: BunkerIdentity) {
  editing.value = identity.pubkey
  draft.value = identity.label
  error.value = undefined
}

async function save(identity: OnBunker<BunkerIdentity>) {
  error.value = undefined
  try {
    await $fetch(at(identity), { method: 'PATCH', body: { label: draft.value.trim() } })
    editing.value = undefined
    await identities.refresh()
  } catch {
    error.value = 'The label could not be saved: give it one of up to 100 characters.'
  }
}

/** The bunker's `error` code from a refused request, which the proxy passes on under `data`. */
function errorCode(failure: unknown): string | undefined {
  return (failure as { data?: { data?: { error?: string } } })?.data?.data?.error
}

async function create() {
  const label = newLabel.value.trim()
  if (!label) return
  error.value = undefined
  created.value = undefined
  retired.value = undefined
  creating.value = true
  try {
    // With one bunker, the default's; with several, the one picked.
    const where = several.value ? bunkers.base(newBunker.value) : '/api/bunker'
    const identity = await $fetch<BunkerIdentity>(`${where}/identities`, { method: 'POST', body: { label } })
    newLabel.value = ''
    created.value = identity.label
    await identities.refresh()
  } catch (failure) {
    error.value = errorCode(failure) === 'root_key_unavailable'
      ? 'The identity was not created: the bunker cannot read its root credential (BANCWR_ROOT_KEY_FILE). Nothing was changed.'
      : 'The identity was not created: give it a label of up to 100 characters.'
  } finally {
    creating.value = false
  }
}

/** What retiring `identity` revokes, in words. */
function revokes(identity: BunkerIdentity): string {
  const count = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`
  const connections = count(identity.usage?.connections ?? 0, 'connected app', 'connected apps')
  const tokens = count(identity.usage?.tokens ?? 0, 'unused connection token', 'unused connection tokens')
  return `${connections} and ${tokens}`
}

async function retire(identity: OnBunker<BunkerIdentity>) {
  error.value = undefined
  created.value = undefined
  try {
    await $fetch(at(identity), { method: 'DELETE' })
    retiring.value = undefined
    retired.value = identity.label
    await identities.refresh()
  } catch {
    error.value = `${identity.label} could not be retired. Reload the page and try again.`
  }
}
</script>

<template>
  <UCard data-testid="identities-section">
    <template #header>
      <h2 class="font-semibold">
        Identities
      </h2>
      <p class="text-sm text-muted">
        The Nostr keys this bunker signs as. Each connection signs as one of them.
      </p>
    </template>

    <UAlert
      v-if="error"
      color="error"
      variant="subtle"
      :title="error"
      class="mb-3"
      data-testid="identities-error"
    />
    <UAlert
      v-if="created"
      color="success"
      variant="subtle"
      :title="`Created ${created}. Grant it to members on their team page, and take a backup now: its key exists only in this bunker and its backups.`"
      class="mb-3"
      data-testid="identity-created"
    />
    <UAlert
      v-if="retired"
      color="neutral"
      variant="subtle"
      :title="`Retired ${retired}. Its key is destroyed, and its signatures stay in the log.`"
      class="mb-3"
      data-testid="identity-retired"
    />
    <ul class="divide-y divide-default">
      <li
        v-for="identity in list"
        :key="`${identity.bunker ?? ''}:${identity.pubkey}`"
        class="flex flex-col gap-2 py-3"
        :data-identity="identity.pubkey"
      >
        <div class="flex flex-col gap-2 sm:flex-row sm:items-center">
          <div class="min-w-0 flex-1">
            <div
              v-if="editing === identity.pubkey"
              class="flex gap-2"
            >
              <UInput
                v-model="draft"
                maxlength="100"
                class="w-full"
                :aria-label="`Label for ${identity.label}`"
              />
              <UButton
                size="sm"
                @click="save(identity)"
              >
                Save
              </UButton>
            </div>
            <p
              v-else
              class="text-sm font-medium"
            >
              {{ identity.label }}
              <UBadge
                v-if="several"
                color="neutral"
                variant="outline"
                size="sm"
                class="ml-1"
                icon="i-lucide-server"
                data-testid="identity-bunker"
              >
                {{ bunkers.label(identity.bunker) }}
              </UBadge>
              <UBadge
                v-if="identity.is_primary"
                color="neutral"
                variant="subtle"
                size="sm"
                class="ml-1"
              >
                Primary
              </UBadge>
              <UBadge
                v-if="identity.owner"
                color="info"
                variant="subtle"
                size="sm"
                class="ml-1"
                icon="i-lucide-user-round-key"
                data-testid="identity-owned"
              >
                A member's own key
              </UBadge>
              <UBadge
                v-if="!identity.available"
                color="warning"
                variant="subtle"
                size="sm"
                class="ml-1"
                data-testid="identity-not-loaded"
              >
                Loads when the bunker restarts
              </UBadge>
            </p>
            <code class="text-xs text-muted break-all">{{ identity.npub ?? identity.pubkey }}</code>
            <p
              v-if="identity.owner"
              class="mt-1 text-xs text-muted break-words"
              data-testid="identity-owner"
            >
              Only its owner, {{ ownerOf(identity) }}, uses it. Nobody else in the console can issue
              tokens on it, sign as it or remove it. The host operator can retire it with
              <code>bunker remove-key --identity</code>.
            </p>
            <div
              v-if="identity.available && !identity.owner && editing !== identity.pubkey"
              class="mt-1 flex flex-wrap gap-1"
              data-testid="identity-edit-links"
            >
              <UButton
                v-for="page in EDIT_PAGES"
                :key="page.path"
                :to="`/identities/${identity.pubkey}/${page.path}`"
                size="xs"
                color="neutral"
                variant="outline"
                :icon="page.icon"
                :aria-label="`${page.label} for ${identity.label}`"
                :data-testid="`identity-edit-${page.path}`"
              >
                {{ page.label }}
              </UButton>
            </div>
          </div>
          <div
            v-if="!identity.owner && editing !== identity.pubkey && retiring !== identity.pubkey"
            class="flex shrink-0 gap-1"
          >
            <UButton
              size="sm"
              color="neutral"
              variant="ghost"
              icon="i-lucide-pencil"
              :aria-label="`Rename ${identity.label}`"
              @click="edit(identity)"
            >
              Rename
            </UButton>
            <UButton
              v-if="!identity.is_primary"
              size="sm"
              color="neutral"
              variant="ghost"
              icon="i-lucide-archive"
              :aria-label="`Retire ${identity.label}`"
              data-testid="identity-retire"
              @click="retiring = identity.pubkey"
            >
              Retire
            </UButton>
          </div>
        </div>
        <div
          v-if="retiring === identity.pubkey"
          class="rounded-md border border-default p-3 text-sm"
          data-testid="identity-retire-confirm"
        >
          <p>
            Retire {{ identity.label }}? This revokes {{ revokes(identity) }}, removes every member's
            access to it, and destroys its key. Nothing can sign as it again unless you restore a
            backup taken before now. Its signatures stay in the log.
          </p>
          <div class="mt-2 flex gap-2">
            <UButton
              size="sm"
              color="error"
              @click="retire(identity)"
            >
              Retire {{ identity.label }}
            </UButton>
            <UButton
              size="sm"
              color="neutral"
              variant="ghost"
              @click="retiring = undefined"
            >
              Cancel
            </UButton>
          </div>
        </div>
      </li>
    </ul>

    <form
      class="mt-4 flex flex-col gap-2 border-t border-default pt-4"
      data-testid="identity-create"
      @submit.prevent="create"
    >
      <label
        for="identity-create-label"
        class="text-sm font-medium"
      >
        Create an identity
      </label>
      <p class="text-xs text-muted">
        The bunker generates a new key and encrypts it under its root credential. The key is never
        shown and can't be exported, so if this bunker's database and every backup are lost, the
        identity is gone for good. Take a backup after creating one.
      </p>
      <div class="flex gap-2">
        <USelect
          v-if="several"
          v-model="newBunker"
          :items="creatable"
          class="w-48 shrink-0"
          aria-label="Bunker to create it on"
          data-testid="identity-create-bunker"
        />
        <UInput
          id="identity-create-label"
          v-model="newLabel"
          maxlength="100"
          placeholder="Sales"
          class="w-full"
        />
        <UButton
          type="submit"
          size="sm"
          :loading="creating"
          :disabled="!newLabel.trim() || (several && !newBunker)"
        >
          Create identity
        </UButton>
      </div>
    </form>

    <template #footer>
      <p class="text-xs text-muted">
        To use a key you already have, run <code>bunker import-key --add</code> on the host, then restart the bunker; see
        "More than one identity" in <code>docs/operating.md</code>. Grant members an identity on their team page.
      </p>
    </template>
  </UCard>
</template>
