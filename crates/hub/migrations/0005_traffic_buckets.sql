-- Hourly traffic buckets (src/traffic_store.rs, docs/designs/hub-event-bus-2026-12-07.md,
-- section 5.2). The 5s flush adds each delta to BOTH the cumulative traffic table (0004) and
-- the current hour bucket here, in one explicit transaction. Daily/monthly totals and the
-- 24h/30d trend are computed from these hourly rows within a 90-day window (no daily tier);
-- rows older than 90 days are pruned. Additive (the schema rule): machine_id carries no FK,
-- mirroring 0004, so a machine's history outlives its allowlist row; the account FK cascades.

CREATE TABLE traffic_buckets (
    account_id BIGINT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    machine_id TEXT NOT NULL,
    hour_start_ms BIGINT NOT NULL,
    browser_wire_in BIGINT NOT NULL DEFAULT 0,
    browser_wire_out BIGINT NOT NULL DEFAULT 0,
    browser_orig_in BIGINT NOT NULL DEFAULT 0,
    browser_orig_out BIGINT NOT NULL DEFAULT 0,
    tunnel_in BIGINT NOT NULL DEFAULT 0,
    tunnel_out BIGINT NOT NULL DEFAULT 0,
    PRIMARY KEY (account_id, machine_id, hour_start_ms)
);
