// The service with the gate library replaced by the stub: one bundle, so the test reads the
// stub's recorded calls from the same module instance the service talks to.
export { GateService } from '../../src/host/gate-service'
export { StatusModel } from '../../src/host/status'
export { calls } from '@dsh-remote-computer/gate'
