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
//
// What the approver reads is what would be signed (#156): hidden and direction-changing characters in
// the content, an encrypt's text, the tags and the app's and member's names are shown as markers,
// with a warning; a kind 27235 login shows the site and path it is for; a `p` tag shows its npub; a
// date more than a day from when the bunker received the request is flagged; and long text is cut
// until the approver asks to see it all. None of it changes what is signed.
//
// With several bunkers (#151) every bunker's held requests are listed, each named with its bunker,
// and each is decided on its own bunker, by whoever administers it or leads the department there.
//
// A request held on a member's own key (#138, amendment 3 to the signing approval ADR) is listed and
// decided by its owner alone, their own apps' requests included. Administrators and leads never see it.
import { npubEncode } from 'nostr-tools/nip19'
import type { ApprovalScope, ApproveRequest, EncryptionMethod, PendingApproval } from '#shared/types/bunker'
import type { OnBunker } from '~/composables/useBunkers'
import { isForbidden } from '~/utils/access'
import { bunkerRefusal } from '~/utils/bunker-error'
import { isDecrypt, kindLabel, methodLabel, relativeTime } from '~/utils/connections'
import { countHidden } from '~/utils/hidden-characters'
import { clockSkew, describeSkew, httpAuthTarget, preview, pTagNpub, type HttpAuthTarget } from '~/utils/approval-preview'

const props = defineProps<{ focus?: string }>()

const auth = useAuth()
const { bunkers, several: severalBunkers, base, label: bunkerLabel } = useBunkers()
/** Whether the member administers a request's bunker: their role there, with several (#151). */
function administers(bunker: string | undefined): boolean {
  if (!severalBunkers.value) return auth.state.value.status === 'signed-in' && auth.state.value.role === 'administrator'
  const id = bunker ?? bunkers.value.find(b => b.default)?.id
  return bunkers.value.find(b => b.id === id)?.role === 'administrator'
}
const isAdministrator = computed(() => (auth.state.value.status === 'signed-in' && auth.state.value.role === 'administrator')
  || (severalBunkers.value && bunkers.value.some(b => b.role === 'administrator')))
// Administrators decide every request but those on another member's own key, which are its owner's
// alone (#138), and a lead their departments' (#147); the bunker checks it.
const { list: identities, isLead, mine } = useIdentities()
/** The identity a request signs as, on its own bunker: each bunker has its own primary (#151). */
function identityOf(request: OnBunker<PendingApproval>) {
  const onBunker = identities.value.filter(i => !request.bunker || !i.bunker || i.bunker === request.bunker)
  return request.identity_pubkey ? onBunker.find(i => i.pubkey === request.identity_pubkey) : onBunker.find(i => i.is_primary)
}
const mayDecide = (request: OnBunker<PendingApproval>) => {
  const identity = identityOf(request)
  // The member's own key (#138): theirs alone to decide.
  if (identity?.owner) return identity.owner === self.value
  return administers(request.bunker) || identity?.my_role === 'lead'
}
/** "Brand B on Root": the identity and the bunker a request is held on, named with several bunkers. */
function heldOn(request: OnBunker<PendingApproval>): string {
  const identity = identityOf(request)?.label ?? (request.identity_pubkey ? `${request.identity_pubkey.slice(0, 8)}…` : 'its primary identity')
  return `${identity} on ${bunkerLabel(request.bunker)}`
}
const self = computed(() => auth.state.value.status === 'signed-in' ? auth.state.value.pubkey : '')
/** Who decides what is listed. Requests on a member's own key are theirs alone (#138), even when they
 * also administer the bunker or lead a department. */
const explainer = computed(() => {
  const decides = isAdministrator.value || isLead.value
  if (mine.value.length) {
    return `Nothing below is signed until it is approved. You decide the requests held on your own key; ${decides ? 'an administrator or a lead of its department' : 'an administrator'} decides the rest.`
  }
  return decides
    ? 'Nothing below is signed until an administrator or a lead of its department approves it.'
    : 'An administrator must approve these before the bunker signs them.'
})

const { data, error, refresh } = useAllBunkers<PendingApproval>('/approvals', 'approvals')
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

async function decide(request: OnBunker<PendingApproval>, decision: 'approve' | 'reject', scope: ApprovalScope = 'once') {
  busy.value = request.id
  actionError.value = undefined
  decided.value = undefined
  const note = notes.value[request.id]?.trim()
  // Approving names exactly what was shown: the event id, or an encryption call's digest.
  const binding: ApproveRequest = request.digest ? { digest: request.digest } : { event_id: request.event_id ?? undefined }
  try {
    // To the bunker holding the request (#151).
    const answer = await $fetch<{ settled?: number }>(`${base(request.bunker)}/approvals/${encodeURIComponent(request.id)}/${decision}`, {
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

/** The text to read, before decrypting: an encrypt's plaintext, or a request to sign's content. */
function readable(request: PendingApproval): string {
  const method = cryptoMethod(request)
  if (method) return isDecrypt(method) ? '' : request.payload ?? ''
  return request.content ?? ''
}

/** Hidden or direction-changing characters anywhere the approver reads, the whole text included. */
function hiddenCount(request: PendingApproval): number {
  return countHidden(readable(request))
    + (request.tags ?? []).reduce((sum, tag) => sum + countHidden(JSON.stringify(tag)), 0)
    + countHidden(request.client_name)
    + countHidden(request.member_name)
}

/** Requests whose long text the approver has asked to see in full. */
const expanded = ref<Record<string, boolean>>({})

function shown(request: PendingApproval, text: string): { shown: string, cut: number } {
  return expanded.value[request.id] ? { shown: text, cut: 0 } : preview(text)
}

/** What a kind 27235 request to sign would log in to, or null for any other request. */
function loginTarget(request: PendingApproval): HttpAuthTarget | null {
  return request.kind === 27235 && !cryptoMethod(request) ? httpAuthTarget(request.tags) : null
}

function problem(request: PendingApproval): string {
  const found = loginTarget(request)
  return found && 'problem' in found ? found.problem : ''
}

function target(request: PendingApproval): Exclude<HttpAuthTarget, { problem: string }> {
  return loginTarget(request) as Exclude<HttpAuthTarget, { problem: string }>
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
      :title="explainer"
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
      :key="`${request.bunker ?? ''}:${request.id}`"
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
          From <ApprovalsApprovalText :text="request.client_name ?? 'an unnamed app'" /> (unverified), connected for <ApprovalsApprovalText :text="who(request)" />
          <template v-if="severalBunkers">
            · <span data-testid="approval-bunker">as {{ heldOn(request) }}</span>
          </template>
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
        <UAlert
          v-if="hiddenCount(request) > 0"
          color="warning"
          variant="subtle"
          icon="i-lucide-eye-off"
          :title="hiddenCount(request) === 1 ? 'This request contains 1 hidden character.' : `This request contains ${hiddenCount(request)} hidden characters.`"
          description="Each is shown below as a marker, such as [U+202E]. These characters change how text looks, or hide text, without showing themselves. The bunker would sign them as sent. Don't approve unless you know why they are there."
          data-testid="approval-hidden-warning"
        />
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
            v-if="isDecrypt(cryptoMethod(request)!)"
            class="whitespace-pre-wrap break-words rounded bg-elevated p-3 text-sm font-sans"
            data-testid="approval-payload"
          >{{ request.payload }}</pre>
          <pre
            v-else
            class="whitespace-pre-wrap break-words rounded bg-elevated p-3 text-sm font-sans"
            data-testid="approval-payload"
          ><ApprovalsApprovalText :text="shown(request, readable(request)).shown" /></pre>
        </template>
        <pre
          v-else
          class="whitespace-pre-wrap break-words rounded bg-elevated p-3 text-sm font-sans"
          data-testid="approval-content"
        ><ApprovalsApprovalText :text="shown(request, readable(request)).shown" /></pre>
        <p
          v-if="shown(request, readable(request)).cut > 0"
          class="flex flex-wrap items-center gap-2 text-xs text-muted"
          data-testid="approval-cut"
        >
          {{ shown(request, readable(request)).cut }} more characters not shown.
          <UButton
            size="xs"
            color="neutral"
            variant="outline"
            data-testid="approval-show-all"
            @click="expanded[request.id] = true"
          >
            Show all
          </UButton>
        </p>
        <div
          v-if="loginTarget(request)"
          class="space-y-1 rounded border border-default p-3 text-sm"
          data-testid="approval-http-auth"
        >
          <p
            v-if="'problem' in loginTarget(request)!"
            class="text-warning"
          >
            This is a login to a website (HTTP auth). {{ problem(request) }}
          </p>
          <template v-else>
            <p>This is a login to a website (HTTP auth):</p>
            <p
              class="font-mono text-xs break-all"
              data-testid="approval-http-auth-target"
            >
              <ApprovalsApprovalText :text="target(request).method ?? '(no method)'" />{{ ' ' }}<span class="font-semibold"><ApprovalsApprovalText :text="target(request).origin" /></span><ApprovalsApprovalText :text="target(request).path" />
            </p>
            <p
              v-if="target(request).payload"
              class="text-xs text-muted break-all"
            >
              Request body SHA-256: <ApprovalsApprovalText :text="target(request).payload!" />
            </p>
          </template>
        </div>
        <div
          v-if="request.tags?.length"
          class="text-xs"
          data-testid="approval-tags"
        >
          <p class="mb-1 text-muted">
            Tags
          </p>
          <div
            v-for="(tag, i) in request.tags"
            :key="i"
            class="mb-1"
          >
            <code class="block break-all rounded bg-elevated px-1.5 py-0.5"><ApprovalsApprovalText :text="JSON.stringify(tag)" /></code>
            <p
              v-if="pTagNpub(tag)"
              class="mt-0.5 break-all text-muted"
              data-testid="approval-tag-npub"
            >
              {{ pTagNpub(tag) }}
            </p>
          </div>
        </div>
        <p
          v-if="request.created_at !== null && request.event_id"
          class="text-xs text-muted break-all"
        >
          Dated {{ new Date(request.created_at * 1000).toLocaleString() }}
          <UBadge
            v-if="clockSkew(request.created_at, request.requested_at) !== null"
            color="warning"
            variant="subtle"
            size="sm"
            data-testid="approval-clock-skew"
          >
            {{ describeSkew(clockSkew(request.created_at, request.requested_at)!) }} it was received
          </UBadge>
          · event id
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
