-- The machine name, persisted (src/machine_grants.rs, docs/designs/hub-machine-name-2026-12-07.md).
--
-- A gate announces its name in the `machine` frame; the Hub kept it in memory only, so a Hub
-- restart or an offline machine fell back to the raw machine id. One row per machine (a device
-- id is one machine, shared by every account granted on it); the name is upserted on register.

CREATE TABLE machines (
    machine_id TEXT PRIMARY KEY,
    name TEXT NOT NULL DEFAULT '',
    first_seen_at_ms BIGINT NOT NULL,
    last_seen_at_ms BIGINT NOT NULL
);