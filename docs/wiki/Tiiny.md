# Tiiny Local AI Device

TRCAA can run chat, log analysis, and RCA on a **Tiiny** local AI device. Tiiny is
a separate piece of hardware that serves open models on your own network. It is the
second free local-model option, beside [Ollama](AI-Providers#5-ollama-local--offline).
Prompts and log content stay on hardware you own.

| Use | Tiiny | Notes |
|-----|-------|-------|
| Chat, log analysis, RCA, post-mortem | Free | Same as Ollama. No license needed. |
| Agentic tool calling (kubectl, shell, Proxmox, MCP tools) | Requires the `AGENTIC` entitlement | Same rule as Ollama. See [Licensing](Licensing). |

Vendor documentation for the device: <https://dev.tiiny.ai/>

---

## Requirements

- A Tiiny device with TiinyOS, and at least one chat model downloaded in TiinyOS.
  TRCAA does not download models. It only loads and unloads models that TiinyOS
  already has.
- A network path from this computer to the device. Any one of these works:
  - **USB-C**: the device shows up as a point-to-point link.
  - **Same LAN**: the device and this computer share a private subnet.
  - **VPN overlay** (for example Tailscale, `100.64.0.0/10`): the address rule accepts
    it. See [Limits](#limits) for what has been tested.
- A Tiiny API key. See [Getting the API key](#getting-the-api-key).

---

## Setup

1. Connect the device by USB-C or put it on the same network.
2. Open **Settings > Tiiny**.
3. Click **Find Tiiny**. If nothing is found, type the device's IPv4 address under
   **Or enter its IP address** and click **Check**. Check asks the device who it is
   and sends no key.
4. Click **Use this device** on the device you expect. The card shows its name,
   serial number, address, and whether the link is USB or Network.
5. Paste the API key under **2. Connect** and click **Connect**.
6. Under **3. Models on ...**, click **Load** on a downloaded model. Wait until its
   state reads `running`. Loading can take a while.
7. Click **Use for chat** on the running model. TRCAA saves a `tiiny` AI provider
   named **Tiiny (Local device)** and makes it the active provider.

The provider also appears under **Settings > AI Providers**. For the `tiiny` type,
that screen links to Settings > Tiiny, where the device, key, and models are managed.

---

## Getting the API key

Run `tiiny auth key` and copy the key it prints. The Tiiny command-line setup is
described at <https://dev.tiiny.ai/>. Keys are device credentials. Do not paste
them into tickets, chats, or screenshots.

TRCAA stores the key with the provider, encrypted with AES-256-GCM like other
provider keys. It is sent only to the confirmed device (see
[Device verification](#device-verification)).

---

## Finding the device

### Automatic (Find Tiiny)

**Find Tiiny** runs three discovery methods at the same time, each listening for
about 1.5 seconds:

| Method | What it does | Link reported |
|--------|--------------|---------------|
| USB peer | For each `/30` point-to-point interface on this computer, takes the other end of the link as a candidate. | `usb` |
| UDP | Sends the discovery token `GADGET_DISCOVER_V1` to UDP port `39217` on each USB peer, on each directly attached subnet's broadcast address, and on `255.255.255.255`. Any address that replies is a candidate. | `network` |
| mDNS | Browses for the service type `_gadget._tcp.local.`. | `network` |

Each candidate then has to pass the address rules and the device checks
(see [Device verification](#device-verification)). Every address that passes is
listed, USB first, so a device connected both ways appears twice. Device IDs are
public, so TRCAA does not hide an address just because another one claims the same
device. If more than one network address claims one device, the page warns you:
choose the address you know is yours.

> **Note:** The UDP and mDNS discovery steps are not part of Tiiny's documented API.
> They come from community reverse-engineering and may stop working after a
> TiinyOS update. Manual IP entry always works if the device is reachable.

### Manual (IP address)

Type the device's IPv4 address. These forms are accepted:

```text
192.168.1.20
http://192.168.1.20
http://192.168.1.20/v1
```

These are refused:

| Input | Why |
|-------|-----|
| A host name such as `tiiny.local` | A name can resolve to a different address after the check. |
| `https://...` | The device serves plain HTTP only. |
| A port such as `192.168.1.20:8080` | The ports are fixed: `80` for the model API and `39218` for the device description. |
| Credentials in the URL, or a query string | Not accepted. |
| Any other path, such as `/v1/chat/completions` | Not accepted. |

Use an address that is on this computer's own network, VPN, or USB link. The
examples above are placeholders. Use the address your device reports.

---

## Address rules

Before any request is sent, TRCAA checks the address. The address must be an
IPv4 address that is one of these:

| Allowed | Refused |
|---------|---------|
| Private addresses (`10/8`, `172.16/12`, `192.168/16`) | Loopback (`127/8`). A local proxy such as LiteLLM on `localhost` cannot pose as a Tiiny. |
| Link-local (`169.254/16`) | This computer's own addresses on any interface |
| Overlay VPN range `100.64.0.0/10`, only when this computer has an address in that range | `0.0.0.0`, multicast, and broadcast addresses |
| Addresses inside a subnet directly attached to this computer, with a prefix from `/8` to `/31` | Public addresses that are not on a directly attached subnet |

The rule for directly attached subnets exists so that a LAN that uses a non-private
range still works. It does not open the internet: a `/4` or `/0` interface, or a
host route, does not count.

---

## Device verification

TRCAA cannot prove a device is genuine. Tiiny devices sign nothing. The checks
below stop casual impersonation, such as a generic OpenAI-compatible server on the
same address, from receiving the key or your prompts. They do not stop a purpose-built
imitation running on another machine, virtual machine or container.

The checks run in this order. The API key is sent only after step 4 passes.

1. **Description document** (no key). `GET http://<ip>:39218/device.json` must return
   JSON with:
   - `discovery_token` equal to `GADGET_DISCOVER_V1`
   - a non-empty `device_id`
   - a `serial_number` that starts with `TNYM`
   - an `ipv4_addresses` entry equal to the address you connected to. Addresses in
     the `100.64.0.0/10` VPN range are exempt, because overlay VPNs do not list the
     address they assign.
2. **Device confirmed.** The `device_id` must match the device you chose under
   **Use this device**. If it differs, the connection is refused and you must
   confirm again.
3. **Anonymous request refused.** `GET http://<ip>/v1/models` with no key must return
   HTTP `401` and a JSON body whose `reason` is `missing_token`.
4. **Key accepted.** `GET http://<ip>/api/v1/models/npu/status` with the key must
   return `200`. The key is sent only at this step and every later step.

Redirects are not followed and the system proxy is not used, so each request reaches
the address that was checked.

---

## Loading and unloading models

The **Models** card lists the chat models TiinyOS has downloaded: type
`Text Generation` or `Image-Text-to-Text`. Other model types (for example, music or
image generation) are not listed. Each model shows a state:

| State | Meaning | Button |
|-------|---------|--------|
| `downloaded` | On disk, not in NPU memory | **Load** |
| `loading` | Being loaded. The page re-reads the device every 3 seconds. | none |
| `running` | In NPU memory and ready | **Use for chat**, **Unload** |

- **Load** asks for confirmation first. The device may unload other models to make
  room, which interrupts their requests.
- **Unload** asks for confirmation first. Any request the model is serving is
  interrupted.
- If there is not enough NPU memory, the device returns HTTP `507` and TRCAA shows
  `Not enough NPU memory for this model`.
- A model that does not report the `Tool Use` feature is never given tools. The
  Models card does not display this flag; it is applied when you choose **Use for
  chat**.
- Every load and unload is written to the audit log (`tiiny_model_load`,
  `tiiny_model_unload`, entity type `tiiny_model`). The log stores the device ID and
  model ID, not the key.

Load and unload only accept model IDs that the device itself listed as chat models.
Anything else is refused before a request is sent.

---

## Using a Tiiny for chat

When the Tiiny provider is active, chat, log analysis, RCA, and post-mortem
generation send requests to the device's OpenAI-compatible endpoint,
`POST http://<ip>/v1/chat/completions`.

| Behavior | Detail |
|----------|--------|
| Streaming | Not supported. Replies arrive in one piece. |
| Timeout | 180 seconds per chat request. Model listing uses 15 seconds. |
| Model check | Before sending, TRCAA checks the model is listed as loaded. If not, it sends nothing. |
| Usage attribution | Each request includes `"app_id": "trcaa"` so the usage appears in the device's statistics. |
| Custom endpoint path and auth header | Ignored for `tiiny` providers. A custom path could send requests somewhere else. |
| Interrupted replies | A `200` response whose body carries an error `code` is treated as a failure. |

### Tool calling and the AGENTIC entitlement

Tool calling is checked the same way as Ollama:

- The Tiiny page turns on `supports_tool_calling` only when the `AGENTIC`
  entitlement is held **and** the chosen model reports `Tool Use`.
- The backend checks the `AGENTIC` entitlement again for every chat message that has
  tool calling on. Without it, the message is refused by the licensing guard.
- Without `AGENTIC`, chat still works. Tools are simply not offered to the model.

Tool calling on `/v1/chat/completions` was verified on a real device with
`openai/gpt-oss-20b`. The vendor documentation reviewed for this release does not
describe tool calls on this endpoint, so treat the behavior as observed and check it
again after firmware updates.

---

## Firewall and macOS permissions

Discovery needs the local network. Manual IP entry needs outbound TCP to the device.

| Platform | What to allow |
|----------|---------------|
| macOS | **Local Network** for TRCAA (System Settings > Privacy & Security). The app declares `NSLocalNetworkUsageDescription` and the Bonjour service `_gadget._tcp`. If the permission is denied, discovery finds nothing; use manual IP entry. |
| Windows | Allow TRCAA through Windows Defender Firewall on private networks. Replies to the discovery probe come back to an ephemeral UDP port that TRCAA opens. |
| Linux | Allow outbound UDP to port `39217` and the inbound replies to the ephemeral port it opens. Your firewall may need a rule for that. |
| All | Allow outbound TCP to the device on ports `80` and `39218`. |

> **Not yet verified:** the macOS permission prompt in a release build, and
> discovery on Windows and Linux. See [Limits](#limits).

---

## Limits

- **Plain HTTP.** The device serves no TLS. Prompts, log excerpts, and the API key
  cross the network unencrypted. Use it only on networks you trust. For remote use,
  put the device behind a VPN such as Tailscale and treat the VPN as the trust
  boundary.
- **Verification is not identity.** The checks above stop casual bypass. A server
  built to imitate the device protocol would pass them. Tiiny has no signature
  scheme that TRCAA can check, and TRCAA cannot authenticate the hardware itself.
- **Discovery is unofficial.** The UDP token, port `39217`, the `device.json`
  document on port `39218`, and the mDNS service type come from community
  reverse-engineering. A TiinyOS update can break them. Manual IP entry is the
  fallback.
- **IPv4 only.** Host names are refused, and IPv6 addresses are not accepted.
- **Localhost is refused.** You cannot use a model server on this computer as a
  Tiiny. Use the Ollama provider for local models, or an OpenAI-compatible provider
  for a proxy.
- **Verified scope.** On a real device, device-description and UDP discovery were
  verified over USB and over Wi-Fi, for both unicast and broadcast. Model
  management, chat, and tool calling were verified on the same device.
  **Not verified:** mDNS discovery, Windows and Linux hosts, VPN access, and the
  macOS release-build Local Network prompt.

---

## Troubleshooting

The messages below are the exact text TRCAA shows.

### Finding and connecting

| Message | Cause | Fix |
|---------|-------|-----|
| `No Tiiny found. Enter its IP address instead.` | Discovery got no replies. Usually a firewall, a missing macOS Local Network permission, or an unofficial protocol change. | Enter the IP address and click **Check**. |
| `No Tiiny answered at <ip>` | `device.json` on port `39218` was unreachable, not JSON, or did not match the checks. The device is off, on another network, or a firewall blocks the port. | Confirm the device is on, the address is right, and port `39218` is reachable. |
| `<ip> is this computer. A Tiiny is a separate device.` | The address belongs to this computer, or is loopback. | Enter the device's address, not this computer's. |
| `<ip> is not on a local or VPN network of this computer` | The address is public and not on a subnet attached to this computer. | Connect the device by USB, LAN, or VPN, then use its private address. |
| `<ip> is not a device address` | Unspecified, multicast, or broadcast address. | Enter a device address. |
| `Enter the Tiiny's IP address, for example 192.168.1.20` | Input was a host name, had a port, had `https://`, or had a path or credentials. | Enter a bare IPv4 address. |
| `The server there does not behave like a Tiiny` | The address answered, but the anonymous request was not refused the way a Tiiny refuses it. | The address is not a Tiiny. Check the address. |
| `Confirm this device under Settings > Tiiny first` | No confirmed device is stored for the provider. | Open Settings > Tiiny, choose the device, and click **Use for chat** again. |
| `A different Tiiny answered at this address. Confirm it again under Settings > Tiiny.` | The device at this address now has a different ID than the confirmed one. | Confirm the device again. |
| `The Tiiny rejected the API key (run `tiiny auth key`)` | The key is wrong or revoked. | Run `tiiny auth key` and paste the new key. |
| `The Tiiny is locked. Unlock it in TiinyOS and try again.` | The device answered `502` to the status request. | Unlock the device in TiinyOS. |
| `Cannot reach the Tiiny: ...` | Network error, timeout, or the device went offline. | Check the cable, Wi-Fi, or VPN, then click **Connect**. |
| `Unexpected reply from the Tiiny: ...` | A reply was not in the expected JSON shape. | Update TRCAA. If it persists, the device firmware may have changed. |
| `The reply is too large to be a Tiiny` | The description reply exceeded 64 KB. | The address is not a Tiiny. Check the address. |
| `The Tiiny returned HTTP <status>` | Any other HTTP error from the device. | Check TiinyOS status on the device. |

### Models

| Message | Cause | Fix |
|---------|-------|-----|
| `No chat model is loaded. Load one under Settings > Tiiny.` | Listing models found none in memory. | Load a model under Settings > Tiiny. |
| `<model> is not loaded. Load it under Settings > Tiiny.` | The chosen model is not `running`. A model still `loading` also produces this message. | Wait for `running`, or load the model. |
| `That is not a chat model on this Tiiny` | Load or unload was asked for an ID the device does not list as a chat model. | Pick the model from the list. |
| `Not enough NPU memory for this model` | The device returned `507`. | Unload another model first. |
| `The model is not ready yet. Try again shortly.` | The device returned `503` during a chat. | Wait and retry. |
| `The model failed, or the Tiiny is locked. Unlock it in TiinyOS.` | The device returned `502` during a chat. | Unlock the device, or load the model again in TiinyOS. |
| `The Tiiny did not complete the request (code <code>)` | The device returned `200` with an error body, for example an interrupted operation. | Retry. If it repeats, unload and load the model. |
| `Tiiny request failed: ...` | Network error during a chat request. | Check the connection to the device. |

### Tool calling

If tool calling does nothing, check that **AGENTIC** is active under
**Settings > License** and that the model shows the `Tool Use` badge. A model without
`Tool Use` is never offered tools. The chat then runs without them.

---

## Developer Notes

| File | Responsibility |
|------|----------------|
| `src-tauri/src/tiiny/net.rs` | Address parsing and the address rules. USB peer and broadcast computation. |
| `src-tauri/src/tiiny/discovery.rs` | UDP, mDNS, and USB candidate discovery and the merge into one list per device. |
| `src-tauri/src/tiiny/verify.rs` | `device.json` and anonymous checks, confirmation, key check, NPU status. |
| `src-tauri/src/tiiny/client.rs` | `Session`: status, load (`/start`), unload (`/stop`), and the model ID check. |
| `src-tauri/src/ai/tiiny.rs` | `TiinyProvider`: chat and model listing, each after verification. |
| `src-tauri/src/commands/tiiny.rs` | Tauri commands and audit entries. |
| `src/pages/Settings/Tiiny.tsx` | The Settings > Tiiny page. |

Endpoints:

| Purpose | Method and path | Port |
|---------|-----------------|------|
| Device description | `GET /device.json` | 39218 |
| Discovery probe | UDP `GADGET_DISCOVER_V1` | 39217 |
| Anonymous check | `GET /v1/models` | 80 |
| NPU status | `GET /api/v1/models/npu/status` | 80 |
| Downloaded models | `GET /api/v1/models/` | 80 |
| Loaded models | `GET /v1/models` | 80 |
| Load / unload | `POST /api/v1/models/{id}/start` and `/stop` | 80 |
| Chat | `POST /v1/chat/completions` | 80 |

Live test against a real device (ignored by default): see
[Development Setup](Development-Setup#live-tiiny-device-test).

---

## Related

- [AI Providers](AI-Providers#tiiny-local-device)
- [Licensing](Licensing#free-local-ai-and-paid-agentic-features)
- [Security Model](Security-Model#tiiny-device-trust-boundary)
- [Troubleshooting](Troubleshooting#tiiny-device)
- [ADR-011: Native Tiiny Provider](../architecture/adrs/ADR-011-native-tiiny-provider.md)

## Running TRCAA on the Tiiny (web edition)

The same app can run on the device as a container and be used from a browser.
It is the desktop UI and commands served over HTTP (ADR-012).

| Setting | Meaning |
|---|---|
| `TIINY_BASE_URL` | The device's OpenAI-compatible gateway. Compose default: `http://host.docker.internal:8800/v1` |
| `TIINY_API_KEY` | Injected by the Tiiny. Stays on the server |
| `TRCAA_WEB_PASSWORD` | Optional sign-in password, at least 8 characters. Without it there is no sign-in |
| `TRCAA_WEB_ALLOWED_HOSTS` | Extra host names to answer to, comma-separated. IP addresses, `localhost`, `*.local` and single-word names are always accepted |
| `TRCAA_WEB_HOST`, `TRCAA_WEB_PORT` | Listen address. Image default `0.0.0.0:8080` |

Build and try it on any arm64 computer with Docker, from the repository root:

```sh
docker build -f docker/tiiny/Dockerfile -t trcaa-web .
docker run --rm -p 127.0.0.1:8080:8080 \
  -e TIINY_BASE_URL=http://<tiiny-ip>/v1 -e TIINY_API_KEY -v trcaa-data:/data trcaa-web
```

Releases push `harbor.tftsr.com/tftsr/trcaa-web:<tag>`. `docker/tiiny/docker-compose.yml`
follows the layout store apps use (`tiiny.web.port` label). That layout comes from
other developers' apps, not from Tiiny documentation.

### Differences from the desktop app

- Files are uploaded to and downloaded from the server instead of picked from your computer.
- Integration sign-in through a browser window and in-app updates are not available.
- Commands run inside the container, not on your computer.
- The connection is plain HTTP. Use it on a network you trust. Anyone who can open
  the app can use everything it can, including command execution.
- Settings > Tiiny manages the models of the Tiiny the app runs on.

### Security

- **There is no password by default.** The Tiiny is treated as a trusted local device,
  so anyone on its network, and any other app on it, can use TRCAA. Set
  `TRCAA_WEB_PASSWORD` if that is not what you want.
- Other websites cannot drive the app through your browser: requests must come from
  the page itself and name a local host.
- Sign-in returns a token the browser keeps for that tab only. It is not a cookie, because
  cookies are shared by every app on the same address. Sessions end after 12 hours or a restart.
- Ten wrong passwords lock out that address for five minutes.
- The password and device key are removed from the environment at startup, so shells and
  tools run by the app do not inherit them, and the server process does not let them
  read them from `/proc`.
- The database and its keys are in the same volume. Protect backups of it, or set
  `TRCAA_DB_KEY` and `TRCAA_ENCRYPTION_KEY`.
