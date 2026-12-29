# Draft: Tiiny Agent Store and Developer Questions

Status: **draft, not sent.** Review, fill in the bracketed fields, then send from the
TRCAA author's own mailbox.

---

**To:** dev@tiiny.ai
**From:** [Author name] <[author email]>
**Subject:** Listing a desktop app in the Tiiny Agent Store, and questions on the device API

---

Hello Tiiny team,

I maintain TRCAA (Troubleshooting and RCA Assistant), an MIT-licensed desktop app
built with Tauri for IT incident triage, 5-Whys root cause analysis, and post-mortem
documentation. The core app is free. Some features sit behind paid tiers.

We have added native support for the Tiiny device as a free local-model option. Chat,
log analysis, and RCA run on a Tiiny through its OpenAI-compatible API. Agentic tool
calling is a paid feature, the same as with Ollama. We would like to make this work
well and to do it the right way, so I have a few questions.

**1. Agent Store listing for a desktop app.** Is it possible to list a desktop
application in the Tiiny Agent Store? If so, what is the process, and does a listing
have to run on the device itself? Community repositories suggest that store apps run as
containers on the device. TRCAA is a desktop application, so we would like to know whether a
desktop-only listing is accepted, or what a web-served edition would need to meet.

**2. Terms for commercial and freemium apps.** Could you point us to the terms for
apps that have a free tier and paid tiers? In particular: revenue share or fees,
requirements for licensing and payment handling, and any restrictions on how the app
may use the device.

**3. Discovery protocol.** Our app finds devices with a UDP token on port 39217
(`GADGET_DISCOVER_V1`), with a description document at `/device.json` on port 39218,
and with the mDNS service `_gadget._tcp`. We got these from community
reverse-engineering and our own testing, not from the documentation. Are these supported interfaces that we can rely on across TiinyOS
updates? If they are not, please tell us which discovery method you recommend, or
whether we should rely on manual IP entry only.

**4. Tool calling on chat completions.** We use `POST /v1/chat/completions` with
tool definitions, and the `openai/gpt-oss-20b` model returns tool calls in the
standard format. Is tool calling on this endpoint a supported interface? If it is
not, what is the supported way to get tool calls from a model on the device?

**5. Authenticating a genuine Tiiny.** Today the device serves plain HTTP and we can
only check its behavior. Can a device sign an identity challenge, for example a nonce
signed by a device key that a published certificate can verify? If so, how would an
application obtain and check that? We want our users' API keys and prompts to reach
only a genuine Tiiny.

Thank you for your time. We are happy to test any beta interface you make available.

Best regards,

[Author name]
[Project URL]
