// One bundle for the tunnel-level tests: the hello signer of the shared client and the device
// key loader, so their module instances match the ones the tunnel client uses.
export { createHelloSigner } from '@dsh-remote-computer/client-ts/shared/hello-auth'
export { loadOrCreateDeviceKey } from '../../src/device-key.js'
