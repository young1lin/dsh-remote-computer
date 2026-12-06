# The Signed Welcome — Frontend Integration Example

Stage: teaching sketch, not implemented, not integration-tested. The member names, types and routes of the step that is not built are examples, not existing code and not a decision. Companions: [Overview](overview.example.html#contract-api-01), [Sequence](sequence.example.html#flow), and [Acceptance](review.example.html#review-cases).

<a id="api-scope"></a>
## Integration Boundary

Two frontends touch the example, and neither talks to a machine directly. The Hub's web app (`apps/web`) asks the Hub for an add-machine link and prints it. The plugin's page (`packages/dsh-plugin`) shows the gate's state in plain words. A browser talks to the Hub only; the Hub relays the page to the machine's gate.

Signing in, the second factor, the device allowlist and the access are the Hub's checks, and no page decides them again. The Hub's session lives in a cookie; the join ticket appears in exactly one URL, the one-time link; a token, a cookie, the private header and the launch token never appear in a log line or an answer.

<a id="api-send"></a>
## TS Interface Sketch for the Link and the Gate State

```typescript
type AddMachineLink = {
  ticket: string; // the one-time join ticket
  hubWs?: string; // the /tunnel url, when it is not at the page's origin
  hubKeyId?: string; // reserved today; in the example the Hub's public key
};

type GateState =
  | 'idle' | 'connecting' | 'joined'
  | 'bad-ticket' | 'hub-changed' | 'offline' | 'stopped';

type GateView = {
  state: GateState;
  detail: string; // already redacted: never a ticket, a token or a cookie
};
```

The `GateState` values and the link's fields are those of the gate library today (`packages/drc-gate/src/gate.ts`); only the meaning of `hubKeyId` is the example's. The interface above demonstrates the application-layer input and omits the device key, the hello credential and the tunnel; `AddMachineLink` is what the link parser returns, not a request body.

| Field | Requirement |
| --- | --- |
| `ticket` | One-time and short-lived; the link is the only place it appears; no page logs it |
| `hubWs` | The `/tunnel` url when the Hub's WebSocket is not at the page's origin; compared with the pin |
| `hubKeyId` | Reserved and unchecked today; in the example the key the gate verifies the `welcome` against |
| `state` | Shown with a plain-words sentence; `bad-ticket`, `hub-changed` and `stopped` need an action from the user |
| `detail` | Already redacted by the gate's shared redactor; the page shows it as it is and adds nothing |

Preconditions: the account is signed in with its second factor and its device is on the Hub's allowlist; the machine runs DSH with the plugin.

<a id="api-state"></a>
## Gate States and the Page

```json
{ "state": "hub-changed", "detail": "the Hub wss://hub.example.invalid/tunnel is not the one this machine joined (wss://hub.example.invalid/tunnel); join again" }
```

| Condition | UI and follow-up action |
| --- | --- |
| `idle`, `connecting` | Say that the machine is joining; show no success before `joined` |
| `joined` | The tunnel is up; the machine is online on the Hub's page |
| `hub-changed` | Another Hub, or in the example another key: say that the user must leave and join again; never retry on its own |
| `bad-ticket` | The link was used, has expired or was refused: ask for a new link |
| `offline` | The tunnel is down and reconnects with backoff; say so without blaming the user |
| `stopped` | The Host is stopping the plugin; nothing for the user to do |

<a id="api-errors"></a>
## Failures, Cancellation, and Lifecycle

- A refused `welcome` is final for the process: the page does not retry with another key and offers no "continue anyway".
- A tunnel the Hub closed (`bad_join_ticket`, `machine_revoked`, `machine_left`) keeps its code on the page; the page does not turn it into `offline`.
- Leaving is the user's explicit act and deletes the pin and the device key, as the contract says; unloading the plugin only stops the gate.
- Unload releases the routes, the provider, the gate and its socket; after a reload nothing is registered twice.
- Relayed content is untrusted data: a page renders it and never follows it.

<a id="api-checks"></a>
## Integration Checklist

[C1 first join](review.example.html#review-case-c1), [C2 reconnect](review.example.html#review-case-c2), [C3 another Hub](review.example.html#review-case-c3), [C4 a replayed welcome](review.example.html#review-case-c4), [C5 the page through the Hub](review.example.html#review-case-c5), and [C6 reload](review.example.html#review-case-c6) are all not executed. Before real integration, replace the sketch with the settled wire contract and the real routes, and record the environment, versions, commands, results, and limitations.
