<script setup lang="ts">
// Departments (#147, departments ADR): each identity that isn't administrator only, with its
// members and leads. Administrators see every department and the administrator only identities,
// listed apart; a lead sees the departments they lead and manages them here. The bunker lists to
// each only what they may manage, and refuses anything else.
//
// With several bunkers (#151), every bunker's departments are listed, each named with its bunker:
// its members are that bunker's team, whether the member administers it is that bunker's role,
// and every change goes to it. A bunker whose team can't be read shows its departments with no
// members, and the others keep working.
import type { BunkerIdentity, TeamMember } from '#shared/types/bunker'
import type { OnBunker } from '~/composables/useBunkers'
import { isForbidden } from '~/utils/access'
import { bunkerRefusal } from '~/utils/bunker-error'
import { DEPARTMENT_ERRORS, departmentsOf } from '~/utils/departments'

const auth = useAuth()
const administrator = computed(() => auth.state.value.status === 'signed-in' && auth.state.value.role === 'administrator')
const self = computed(() => auth.state.value.status === 'signed-in' ? auth.state.value.pubkey : '')

const { identities, list } = useIdentities()
const { data: team, error, refresh: refreshTeam } = useFetch<TeamMember[]>('/api/bunker/team', { key: 'departments-team', default: () => [] })

const bunkers = useBunkers()
const { several: severalBunkers } = bunkers
/** Whether an identity is on the default bunker, whose team is `team`. */
const onDefault = (identity: OnBunker<BunkerIdentity>) => bunkers.base(identity.bunker) === '/api/bunker'
// The other bunkers' teams (#151), by bunker id, for the departments they hold.
const requestFetch = useRequestFetch()
const otherBunkers = computed(() => [...new Set(list.value.filter(i => !onDefault(i)).map(i => i.bunker!))])
const { data: otherTeams, refresh: refreshOtherTeams } = useAsyncData<Record<string, TeamMember[]>>('departments-other-teams', async () => {
  const read = await Promise.allSettled(otherBunkers.value.map(id => requestFetch<TeamMember[]>(`${bunkers.base(id)}/team`)))
  return Object.fromEntries(otherBunkers.value.map((id, i) => {
    const result = read[i]!
    return [id, result.status === 'fulfilled' ? result.value : []]
  }))
}, { default: () => ({}), watch: [otherBunkers] })

function teamOf(identity: OnBunker<BunkerIdentity>): TeamMember[] {
  return onDefault(identity) ? team.value ?? [] : otherTeams.value[identity.bunker!] ?? []
}

/** Whether the signed-in member administers the bunker that holds an identity. */
function administers(identity: OnBunker<BunkerIdentity>): boolean {
  if (!severalBunkers.value) return administrator.value
  const role = bunkers.bunkers.value.find(b => b.id === identity.bunker)?.role
  return role === undefined ? administrator.value : role === 'administrator'
}

const departments = computed(() => departmentsOf(list.value))
const adminOnly = computed(() => list.value.filter(identity => identity.admin_only && administers(identity)))
// Whether grants decide who may use the primary (#103, #147), as the bunker holds it: from the
// first identity beside it or the first lead appointed, for good, even once every grant is gone.
// Each bunker decides for its own identities (#151).
function grantsMatter(identity: OnBunker<BunkerIdentity>): boolean {
  return list.value.some(other => other.bunker === identity.bunker && other.grants_matter === true)
}

const actionError = ref<string>()
async function refresh() {
  await Promise.all([identities.refresh(), refreshTeam(), refreshOtherTeams()])
}

async function open(identity: OnBunker<BunkerIdentity>) {
  actionError.value = undefined
  try {
    await $fetch(`${bunkers.base(identity.bunker)}/identities/${encodeURIComponent(identity.pubkey)}`, { method: 'PATCH', body: { admin_only: false } })
    await refresh()
  } catch (failure) {
    const refusal = bunkerRefusal(failure)
    actionError.value = (refusal.error && DEPARTMENT_ERRORS[refusal.error]) ?? 'That change was not accepted. Try again.'
  }
}
</script>

<template>
  <UDashboardPanel id="departments">
    <template #header>
      <AppNavbar title="Departments" />
    </template>

    <template #body>
      <ForbiddenNotice v-if="isForbidden(error)" />
      <div
        v-else
        class="max-w-3xl space-y-6"
      >
        <UAlert
          color="neutral"
          variant="subtle"
          icon="i-lucide-info"
          :title="administrator ? 'Each identity is a department, used by its members.' : 'You lead these departments.'"
          description="Members may sign as their department's identity. Leads add and remove its members, issue its connections and approve its requests."
          data-testid="departments-explainer"
        />
        <UAlert
          v-if="actionError"
          color="error"
          variant="subtle"
          :title="actionError"
        />

        <DepartmentsDepartmentCard
          v-for="identity in departments"
          :key="`${identity.bunker ?? ''}:${identity.pubkey}`"
          :identity="identity"
          :team="teamOf(identity)"
          :administrator="administers(identity)"
          :self="self"
          :grants-matter="grantsMatter(identity)"
          @changed="refresh"
        />
        <p
          v-if="!departments.length"
          class="text-sm text-muted"
          data-testid="departments-empty"
        >
          {{ administrator ? 'Every identity is administrator only.' : 'You lead no departments.' }}
        </p>

        <UCard
          v-if="adminOnly.length"
          data-testid="admin-only-identities"
        >
          <template #header>
            <h2 class="font-semibold">
              Administrator only
            </h2>
            <p class="text-sm text-muted">
              These belong to no department: only administrators sign as them, manage their connections and approve their requests.
            </p>
          </template>
          <ul class="divide-y divide-default">
            <li
              v-for="identity in adminOnly"
              :key="`${identity.bunker ?? ''}:${identity.pubkey}`"
              class="flex flex-wrap items-center justify-between gap-2 py-2"
              :data-admin-only="identity.pubkey"
            >
              <span class="font-medium">
                {{ identity.label }}
                <UBadge
                  v-if="severalBunkers"
                  color="neutral"
                  variant="outline"
                  class="ml-1"
                  icon="i-lucide-server"
                  data-testid="admin-only-bunker"
                >
                  {{ bunkers.label(identity.bunker) }}
                </UBadge>
              </span>
              <UButton
                size="xs"
                variant="ghost"
                data-testid="admin-only-open"
                @click="open(identity)"
              >
                Make it a department
              </UButton>
            </li>
          </ul>
        </UCard>
      </div>
    </template>
  </UDashboardPanel>
</template>
