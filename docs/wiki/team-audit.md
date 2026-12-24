# Team Shared Audit Trail (LAN)

*Team tier — `TEAM_AUDIT`*

TRCAA can share your audit trail and incident history, **read-only**, with other
TRCAA installs on the same local network that hold the **same Team license** — so
a team sees each other's investigations. There is **no server and no cloud**:
it's peer-to-peer over your LAN, consistent with TRCAA's desktop-first, air-gap-
friendly design.

## How it works

- **Discovery:** installs announce themselves on the LAN via mDNS
  (`_trcaa-team._tcp`). The announcement carries a *non-reversible* team id
  derived from your license key — only same-team installs recognise each other,
  and the license key itself is never broadcast.
- **Membership proof:** peers connect over an encrypted **Noise (`XXpsk3`)**
  channel keyed by a secret derived from the Team license key. Completing the
  handshake proves both ends hold the same license — a stranger on the network
  can't complete it.
- **Trust (TOFU):** the first time you pair with a peer you confirm it, and its
  device key is pinned (like SSH known-hosts). If a peer's key later changes,
  syncing halts until you re-pair.
- **Replication:** your app pulls each paired peer's audit log and incident
  history into **read-only** local tables. The audit hash chain is verified
  entry-by-entry on import — if a chain doesn't verify, import stops and the peer
  is flagged, never silently "fixed".

Nothing is ever written back to a teammate, and only audit + incident data is
shared — never credentials, AI keys, PII, integration configs, or your license.

## Turning it on

1. Open **Team** in the sidebar (Team tier required).
2. Toggle **sharing on**. Optionally set a **display name** teammates will see.
3. Teammates on your network appear under **Peers**. Click **Pair** on a
   teammate; a fingerprint is shown — compare it out-of-band with your teammate
   to confirm you paired with the right device.
4. Once paired, click **View** to browse that teammate's audit trail and
   incidents read-only. **Verify chain** re-checks their audit chain integrity.

Sharing is **opt-in** and off by default; every enable/disable and pair/unpair is
written to your own audit trail. Turn sharing off at any time to stop advertising
and syncing.

## Requirements & notes

- All participants need an **active Team license in online mode** (the shared key
  is derived from it).
- Peers must be on the **same LAN** (mDNS/DNS-SD is not routed across subnets by
  default).
- Replication is **read-only** and eventually-consistent (pull on discovery + a
  periodic refresh). It is not real-time collaboration.
- Binary attachments (images/log files) are not shared in this version —
  audit/incident records and their text are.

## Two-machine acceptance test

To validate on real hardware:

1. Install TRCAA on two machines on the same LAN, each activated with the **same
   Team license** (online mode).
2. On both: **Team → turn sharing on**.
3. Each machine should list the other under **Peers** within a few seconds.
4. On machine A, **Pair** machine B (confirm the fingerprint matches what B
   shows for itself).
5. Create an issue and a few audit events on B; on A, **View** B and confirm
   they appear read-only, and **Verify chain** passes.
6. Turn sharing off on B; A should stop receiving updates. Turn it back on and
   confirm sync resumes (no duplicates).
7. Non-team / free installs on the same LAN must neither appear nor be able to
   pair.

## Troubleshooting

- **No peers appear:** confirm both have a Team license (online), sharing is on,
  and they're on the same subnet. Some networks block mDNS — check client
  isolation on the Wi-Fi AP.
- **"key changed" status:** the peer's device key differs from the pinned one
  (reinstall, or an impersonation attempt). Unpair and re-pair after verifying
  the fingerprint with your teammate.
- **"chain error" status:** the teammate's replicated audit chain failed
  verification. Import stopped at the last good entry; the good prefix is
  retained. Re-pair or ask the teammate to check their local audit integrity.
