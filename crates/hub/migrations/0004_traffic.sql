-- Per-account x machine traffic totals (src/traffic_store.rs, docs/designs/hub-traffic-2026-12-07.md).
--
-- The relay counts six byte counters per (account, machine): the browser hop's wire and original
-- bytes, and the tunnel hop's payload bytes, inbound and outbound. A background task flushes
-- counter deltas here every few seconds; on start the registry seeds from these rows so totals
-- continue across a restart. Additive (the schema rule): 0003 is the machines table.

CREATE TABLE traffic (
    account_id BIGINT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    machine_id TEXT NOT NULL,
    browser_wire_in BIGINT NOT NULL DEFAULT 0,
    browser_wire_out BIGINT NOT NULL DEFAULT 0,
    browser_orig_in BIGINT NOT NULL DEFAULT 0,
    browser_orig_out BIGINT NOT NULL DEFAULT 0,
    tunnel_in BIGINT NOT NULL DEFAULT 0,
    tunnel_out BIGINT NOT NULL DEFAULT 0,
    updated_at_ms BIGINT NOT NULL DEFAULT 0,
    PRIMARY KEY (account_id, machine_id)
);