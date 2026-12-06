# @dsh-remote-computer/client-ts

The TypeScript shared core of the gateway line of 2026-12-03
([docs/designs/gateway-final-2026-12-03.md](../../docs/designs/gateway-final-2026-12-03.md)), kept for one
consumer: the page-tunnel gate library ([packages/drc-gate](../drc-gate)), which the DSH plugin bundles on
the machine side.

Source only: `.ts` files imported directly. TypeScript resolves them through the `exports` map
(`moduleResolution: Bundler`), Node loads them with type stripping (the gate's unit tests), and esbuild inlines
them into the plugin's bundle. There is no build step and no JavaScript output.

## Layout

- `src/shared/keys.ts`: the device key of a gate (an Ed25519 signing key and an X25519 key) and the codecs the
  credential uses (base64, base64url, hex).
- `src/shared/hello-auth.ts`: the signed hello a tunnel gate sends (`createHelloSigner`, `verifyHelloAuth`),
  the same statement the Rust gate signs in `crates/drc-client-core`.

The gate reads the modules as `@dsh-remote-computer/client-ts/shared/<name>`.

## Scope

These two modules are the whole package; the page-tunnel codec (frame, payload, credit, limits, connection)
is the gate library's own (`packages/drc-gate/src/codec`), and the Hub's side of the hello credential is the
Rust crate `drc-protocol` (`crates/drc-protocol/src/lib.rs`).

## Checks

`pnpm typecheck` is the package's own gate; the gate library's tests (`pnpm test` in `packages/drc-gate`)
exercise the hello signer and the key arithmetic against an in-process fake Hub, and the plugin's bundle
proves the modules still inline.
