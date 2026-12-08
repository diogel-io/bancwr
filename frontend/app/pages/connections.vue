<script setup lang="ts">
// Apps connected to the bunker for the signed-in member (#31), over #53's connections: every app
// signs as one of the bunker's identities, authorised for a member. For administrators and signers
// (#77): signers see and revoke theirs, administrators all but those on another member's own key
// (#138). Administrators issue tokens for admins
// and signers; signers issue, see and revoke their own (#142), and a department lead their
// departments' as well, for its members (#147). An app that shows its own
// nostrconnect:// code is connected here too, under the same rules (#148). With several bunkers
// (#151) every bunker's are listed, each named with its bunker, and a token or a code goes to the
// bunker holding the identity chosen.
import { isForbidden } from '~/utils/access'

const {
  pubkey, isAdministrator, administers, managesAny, severalBunkers, connections, tokens, team, memberName, refresh, revoke, revokeToken, issue, preview, connectApp
} = useConnections()

// The identities (#103): named on each row, and chosen when issuing, only once there are several.
const { list: identities, several, mine } = useIdentities()
const { label: bunkerName } = useBunkers()

/** The identity a row signs as, on its own bunker: each bunker has its own primary (#151). */
function identityLabel(bunker: string | undefined, pubkey: string | null | undefined): string {
  const onBunker = identities.value.filter(i => !bunker || !i.bunker || i.bunker === bunker)
  if (!pubkey) return onBunker.find(i => i.is_primary)?.label ?? 'Primary'
  return onBunker.find(i => i.pubkey === pubkey)?.label ?? `${pubkey.slice(0, 8)}…`
}
/** The bunker a row is on, named only with several (#151). */
const bunkerLabel = (bunker: string | undefined) => severalBunkers.value ? bunkerName(bunker) : undefined

const showEnded = ref(false)
const actionError = ref<string>()

const list = computed(() => connections.data.value ?? [])
const shown = computed(() => list.value.filter(c => showEnded.value || !c.revoked_at))
const ended = computed(() => list.value.filter(c => c.revoked_at).length)
const unused = computed(() => (tokens.data.value ?? []).filter(t => !t.used_at && !t.revoked_at && new Date(t.expires_at).getTime() > Date.now()))

async function act(work: () => Promise<void>) {
  actionError.value = undefined
  try {
    await work()
  } catch (failure) {
    const status = (failure as { statusCode?: number }).statusCode
    actionError.value = status === 404
      ? 'That connection has already ended, or is not yours to revoke.'
      : 'The bunker did not accept that. Try again.'
  }
}
</script>

<template>
  <UDashboardPanel id="connections">
    <template #header>
      <AppNavbar title="Connected apps" />
    </template>

    <template #body>
      <ForbiddenNotice v-if="isForbidden(connections.error.value)" />
      <div
        v-else
        class="max-w-3xl space-y-6"
      >
        <UAlert
          color="neutral"
          variant="subtle"
          icon="i-lucide-info"
          :title="mine.length ? 'These apps sign as one of this bunker\'s keys, or as your own key under My key.' : 'These apps sign as this bunker\'s key, not your own.'"
          description="Each was authorised for you, by you or an administrator, and can sign only the kinds listed."
          data-testid="connections-explainer"
        />

        <!-- The member's own key, held by the bunker (#138): only they use it. -->
        <IdentitiesOwnKeySection @removed="refresh" />

        <UAlert
          v-if="actionError"
          color="error"
          variant="subtle"
          :title="actionError"
          data-testid="connections-error"
        />

        <UCard>
          <template #header>
            <div class="flex flex-wrap items-center justify-between gap-2">
              <h2 class="font-semibold">
                {{ isAdministrator ? 'Connected apps' : managesAny ? 'Apps connected for you and your departments' : 'Apps connected for you' }}
              </h2>
              <USwitch
                v-if="ended > 0"
                v-model="showEnded"
                :label="`Show ended (${ended})`"
              />
            </div>
          </template>

          <ul
            v-if="shown.length > 0"
            class="divide-y divide-default"
            data-testid="connections-list"
          >
            <ConnectionsConnectionRow
              v-for="connection in shown"
              :key="`${connection.bunker ?? ''}:${connection.id}`"
              :connection="connection"
              :for-name="managesAny ? memberName(connection.for_pubkey) : undefined"
              :revoked-by-name="connection.revoked_by ? memberName(connection.revoked_by) : undefined"
              :identity-label="several ? identityLabel(connection.bunker, connection.identity_pubkey) : undefined"
              :bunker-label="bunkerLabel(connection.bunker)"
              @revoke="act(() => revoke(connection.id, connection.bunker))"
            />
          </ul>
          <div
            v-else
            class="text-sm text-muted"
            data-testid="connections-empty"
          >
            <p>No apps are connected {{ isAdministrator ? 'to this bunker' : 'for you' }}.</p>
            <p>
              Connect one from its nostrconnect:// code, or issue a connection token below.
            </p>
          </div>
        </UCard>

        <UCard>
          <template #header>
            <h2 class="font-semibold">
              Connect an app
            </h2>
            <p class="text-sm text-muted">
              For an app that shows a nostrconnect:// code instead of asking for a bunker:// string.
            </p>
          </template>
          <ConnectionsConnectApp
            :members="team.data.value ?? []"
            :self="pubkey"
            :administrator="isAdministrator"
            :administers="severalBunkers ? administers : undefined"
            :bunker-label="severalBunkers ? bunkerName : undefined"
            :identities="identities"
            :preview="preview"
            :connect="connectApp"
          />
        </UCard>

        <UCard>
          <template #header>
            <h2 class="font-semibold">
              Issue a connection token
            </h2>
            <p class="text-sm text-muted">
              A single-use bunker:// string for one app, which may then sign only the kinds chosen here.
            </p>
          </template>
          <ConnectionsIssueToken
            :members="team.data.value ?? []"
            :self="pubkey"
            :administrator="isAdministrator"
            :administers="severalBunkers ? administers : undefined"
            :bunker-label="severalBunkers ? bunkerName : undefined"
            :issue="issue"
            :identities="identities"
          />
        </UCard>

        <UCard v-if="unused.length > 0">
          <template #header>
            <h2 class="font-semibold">
              Unused tokens
            </h2>
          </template>
          <ul
            class="divide-y divide-default"
            data-testid="tokens-list"
          >
            <ConnectionsTokenRow
              v-for="token in unused"
              :key="`${token.bunker ?? ''}:${token.id}`"
              :token="token"
              :for-name="memberName(token.for_pubkey)"
              :identity-label="several ? identityLabel(token.bunker, token.identity_pubkey) : undefined"
              :bunker-label="bunkerLabel(token.bunker)"
              @revoke="act(() => revokeToken(token.id, token.bunker))"
            />
          </ul>
        </UCard>
      </div>
    </template>
  </UDashboardPanel>
</template>
