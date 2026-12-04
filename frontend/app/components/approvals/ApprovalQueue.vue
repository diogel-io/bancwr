<script setup lang="ts">
// Requests held for approval before signing (#102). Each shows the event as the bunker will sign
// it: kind, content as plain text, tags, created_at and event id, with who asked and which app.
// Administrators, and the leads of its department (#147), approve or reject, with an optional note
// the app is shown; approving names the event id seen here, so a different event cannot be
// approved by mistake. Signers see their own requests waiting, without the buttons, and a lead
// their departments' as well. Refreshed every few seconds.
//
// A connection with "ask before refusing" (#163) also holds what it isn't granted: a kind to sign,
// or an encryption call, shown as its method, the other party and the payload, and approved by
// naming its digest. Those can be approved once, approved always (the kind or method is added to
// that app's connection, never for a login), or rejected. A decrypt's result is never shown here.
import { npubEncode } from 'nostr-tools/nip19'
import type { ApprovalScope, ApproveRequest, EncryptionMethod, PendingApproval } from '#shared/types/bunker'
import { isForbidden } from '~/utils/access'
import { bunkerRefusal } from '~/utils/bunker-error'
import { isDecrypt, kindLabel, methodLabel, relativeTime } from '~/utils/connections'

const props = defineProps<{ focus?: string }>()

const auth = useAuth()
const isAdministrator = computed(() => auth.state.value.status === 'signed-in' && auth.state.value.role === 'administrator')
// Administrators decide every request, and a lead their departments' (#147); the bunker checks it.
const { leads, isLead } = useIdentities()
const mayDecide = (request: PendingApproval) => isAdministrator.value || leads(request.identity_pubkey)
const self = computed(() => auth.state.value.status === 'signed-in' ? auth.state.value.pubkey : '')

const { data, error, refresh } = useFetch<PendingApproval[]>('/api/bunker/approvals', { key: 'approvals', default: () => [] })
const requests = computed(() => data.value ?? [])
const focused = computed(() => props.focus && requests.value.find(r => r.id === props.focus))

const notes = ref<Record<string, string>>({})
const busy = ref<string>()
const actionError = ref<string>()
const decided = ref<string>()
const now = ref(Date.now())

let timer: ReturnType<typeof setInterval> | undefined
onMounted(() => {
  timer = setInterval(() => {
    now.value = Date.now()
    void refresh()
  }, 5000)
  if (props.focus) {
    nextTick(() => document.querySelector(`[data-approval="${props.focus}"]`)?.scrollIntoView({ block: 'center' }))
  }
})
onBeforeUnmount(() => clearInterval(timer))

const ERRORS: Record<string, string> = {
  not_found: 'That request has already been decided, or it timed out.',
  event_changed: 'That is not the event waiting. Check it again before approving.',
  request_changed: 'That is not the request waiting. Check it again before approving.',
  not_grantable: 'This request can only be approved once.',
  connection_ended: 'The app\'s connection has ended, or may no longer ask for this, so nothing was done.',
  peer_refused: 'The other party is now a connected app\'s key, so nothing was encrypted or decrypted. The app was told.'
}

/** The encryption method of an encryption call (#163), or undefined for a request to sign. */
function cryptoMethod(request: PendingApproval): EncryptionMethod | undefined {
  return request.method && request.method !== 'sign_event' ? request.method : undefined
}

function title(request: PendingApproval): string {
  const method = cryptoMethod(request)
  return method ? methodLabel(method) : `Sign ${kindLabel(request.kind ?? 0)}`
}

/** The kind or method approve always would add to the app's connection. */
function grantName(request: PendingApproval): string {
  const method = cryptoMethod(request)
  return method ? methodLabel(method).toLowerCase() : kindLabel(request.kind ?? 0)
}

function npub(pubkey: string): string {
  try {
    return npubEncode(pubkey)
  } catch {
    return pubkey
  }
}

function approvedMessage(request: PendingApproval, scope: ApprovalScope, settled: number): string {
  const done = cryptoMethod(request) ? 'the bunker ran it and sent the result to the app.' : 'the bunker signed it and sent it to the app.'
  if (scope === 'once') return `Approved once: ${done}`
  const others = settled === 1 ? ' 1 other request from the app for the same was approved with it.' : settled > 1 ? ` ${settled} other requests from the app for the same were approved with it.` : ''
  return `Approved always: ${done} The app may now do this without asking.${others}`
}

async function decide(request: PendingApproval, decision: 'approve' | 'reject', scope: ApprovalScope = 'once') {
  busy.value = request.id
  actionError.value = undefined
  decided.value = undefined
  const note = notes.value[request.id]?.trim()
  // Approving names exactly what was shown: the event id, or an encryption call's digest.
  const binding: ApproveRequest = request.digest ? { digest: request.digest } : { event_id: request.event_id ?? undefined }
  try {
    const answer = await $fetch<{ settled?: number }>(`/api/bunker/approvals/${encodeURIComponent(request.id)}/${decision}`, {
      method: 'POST',
      body: decision === 'approve'
        ? { ...binding, ...(scope === 'always' ? { scope } : {}), ...(note ? { note } : {}) }
        : (note ? { note } : {})
    })
    if (decision === 'reject') {
      decided.value = cryptoMethod(request) ? 'Rejected: nothing was encrypted or decrypted, and the app was told.' : 'Rejected: nothing was signed, and the app was told.'
    } else if (request.ungranted) {
      decided.value = approvedMessage(request, scope, answer?.settled ?? 0)
    } else {
      decided.value = 'Approved: the bunker signed it and sent it to the app.'
    }
    notes.value = Object.fromEntries(Object.entries(notes.value).filter(([id]) => id !== request.id))
  } catch (failure) {
    const code = bunkerRefusal(failure).error
    actionError.value = (code && ERRORS[code]) ?? 'The bunker did not accept that. Try again.'
  } finally {
    busy.value = undefined
    await refresh()
  }
}

function who(request: PendingApproval): string {
  if (request.member_pubkey === self.value) return 'you'
  return request.member_name ?? `${request.member_pubkey.slice(0, 8)}…`
}

function exact(iso: string): string {
  return new Date(iso).toLocaleString()
}
</script>

<template>
  <ForbiddenNotice v-if="isForbidden(error)" />
  <div
    v-else
    class="max-w-3xl space-y-4"
  >
    <UAlert
      color="neutral"
      variant="subtle"
      icon="i-lucide-shield-check"
      :title="isAdministrator || isLead ? 'Nothing below is signed until an administrator or a lead of its department approves it.' : 'An administrator must approve these before the bunker signs them.'"
      description="Requests that nobody decides time out, and nothing is signed. The app is told either way."
      data-testid="approvals-explainer"
    />
    <UAlert
      v-if="focus && !focused"
      color="neutral"
      variant="subtle"
      title="That request is no longer waiting: it was decided, or it timed out."
      data-testid="approval-gone"
    />
    <UAlert
      v-if="actionError"
      color="error"
      variant="subtle"
      :title="actionError"
      data-testid="approval-error"
    />
    <UAlert
      v-if="decided"
      color="success"
      variant="subtle"
      :title="decided"
      data-testid="approval-decided"
    />

    <p
      v-if="requests.length === 0"
      class="text-sm text-muted"
      data-testid="approvals-empty"
    >
      Nothing is waiting for approval.
    </p>

    <UCard
      v-for="request in requests"
      :key="request.id"
      :data-approval="request.id"
      :class="request.id === focus ? 'ring-2 ring-primary' : undefined"
    >
      <template #header>
        <div class="flex flex-wrap items-baseline justify-between gap-2">
          <h2 class="flex items-center gap-2 font-semibold">
            {{ title(request) }}
            <UBadge
              v-if="request.ungranted"
              color="warning"
              variant="subtle"
              size="sm"
              data-testid="approval-ungranted"
            >
              Not granted
            </UBadge>
          </h2>
          <p class="text-xs text-muted">
            <span :title="exact(request.requested_at)">asked {{ relativeTime(request.requested_at, now) }}</span>
            ·
            <span
              :title="exact(request.expires_at)"
              data-testid="approval-expires"
            >times out {{ relativeTime(request.expires_at, now) }}</span>
          </p>
        </div>
        <p class="text-sm text-muted">
          From {{ request.client_name ?? 'an unnamed app' }} (unverified), connected for {{ who(request) }}
        </p>
      </template>

      <div class="space-y-3">
        <p
          v-if="request.ungranted"
          class="text-sm text-muted"
          data-testid="approval-ungranted-note"
        >
          This app isn't allowed to {{ cryptoMethod(request) ? 'call' : 'sign' }} {{ grantName(request) }}. It asked anyway, so the request waits here instead of being refused.
        </p>
        <template v-if="cryptoMethod(request)">
          <p
            class="text-xs text-muted break-all"
            data-testid="approval-peer"
          >
            With {{ npub(request.peer_pubkey ?? '') }}
          </p>
          <p
            v-if="isDecrypt(cryptoMethod(request)!)"
            class="text-xs text-muted"
          >
            The encrypted text to read. You won't see what it decrypts to: only the app does.
          </p>
          <p
            v-else
            class="text-xs text-muted"
          >
            The text to encrypt.
          </p>
          <pre
            class="whitespace-pre-wrap break-words rounded bg-elevated p-3 text-sm font-sans"
            data-testid="approval-payload"
          >{{ request.payload }}</pre>
        </template>
        <pre
          v-else
          class="whitespace-pre-wrap break-words rounded bg-elevated p-3 text-sm font-sans"
          data-testid="approval-content"
        >{{ request.content }}</pre>
        <div
          v-if="request.tags?.length"
          class="text-xs"
          data-testid="approval-tags"
        >
          <p class="mb-1 text-muted">
            Tags
          </p>
          <code
            v-for="(tag, i) in request.tags"
            :key="i"
            class="mb-1 block break-all rounded bg-elevated px-1.5 py-0.5"
          >{{ JSON.stringify(tag) }}</code>
        </div>
        <p
          v-if="request.created_at !== null && request.event_id"
          class="text-xs text-muted break-all"
        >
          Dated {{ new Date(request.created_at * 1000).toLocaleString() }} · event id
          <code data-testid="approval-event-id">{{ request.event_id }}</code>
        </p>

        <template v-if="mayDecide(request)">
          <UFormField
            label="Note (optional)"
            help="Recorded in the audit log, and shown to the app if you reject."
          >
            <UInput
              v-model="notes[request.id]"
              class="w-full"
              maxlength="280"
              :aria-label="`Note for request ${request.id}`"
            />
          </UFormField>
          <UAlert
            v-if="request.can_approve_always && cryptoMethod(request) && isDecrypt(cryptoMethod(request)!)"
            color="warning"
            variant="subtle"
            icon="i-lucide-triangle-alert"
            title="Approve always lets this app decrypt anything sent to this identity, from anyone, not only this message."
            data-testid="approval-decrypt-warning"
          />
          <div class="flex flex-wrap justify-end gap-2">
            <UButton
              color="neutral"
              variant="outline"
              icon="i-lucide-x"
              :loading="busy === request.id"
              :disabled="!!busy"
              data-testid="approval-reject"
              @click="decide(request, 'reject')"
            >
              Reject
            </UButton>
            <template v-if="request.ungranted">
              <UButton
                v-if="request.can_approve_always"
                color="neutral"
                variant="outline"
                icon="i-lucide-check-check"
                :loading="busy === request.id"
                :disabled="!!busy"
                :title="`Add ${grantName(request)} to this app's connection, then approve this and any other request from it for the same`"
                data-testid="approval-approve-always"
                @click="decide(request, 'approve', 'always')"
              >
                Approve always
              </UButton>
              <UButton
                icon="i-lucide-check"
                :loading="busy === request.id"
                :disabled="!!busy"
                data-testid="approval-approve"
                @click="decide(request, 'approve')"
              >
                Approve once
              </UButton>
            </template>
            <UButton
              v-else
              icon="i-lucide-check"
              :loading="busy === request.id"
              :disabled="!!busy"
              data-testid="approval-approve"
              @click="decide(request, 'approve')"
            >
              Approve and sign
            </UButton>
          </div>
        </template>
      </div>
    </UCard>
  </div>
</template>
