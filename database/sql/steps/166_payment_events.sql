-- Notices from payment gateways, refunds that staff started, and what the
-- daily comparison found.

-- A notice is stored before the gateway gets its answer and processed after.
-- `notice` holds ids and amounts of a verified notice, never its text.
CREATE TABLE IF NOT EXISTS payment_events (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    provider TEXT NOT NULL,
    event_key VARCHAR(300) NOT NULL,
    notice JSONB NOT NULL,
    order_id BIGINT REFERENCES payment_orders (id) ON DELETE CASCADE,
    -- How often it arrived. A notice without an id of its own (Mollie) says
    -- only that something changed, so each arrival is processed.
    arrivals INTEGER NOT NULL DEFAULT 1,
    received_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    processed_at TIMESTAMPTZ,
    -- changed, unchanged, replayed, stale, unknown_order
    outcome TEXT,
    attempts INTEGER NOT NULL DEFAULT 0,
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_error TEXT,
    UNIQUE (provider, event_key)
);
CREATE INDEX IF NOT EXISTS idx_payment_events_open
    ON payment_events (next_attempt_at) WHERE processed_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_payment_events_order
    ON payment_events (order_id) WHERE order_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_payment_events_time ON payment_events (received_at);

-- Written before the gateway is called, so that a crash loses none.
CREATE TABLE IF NOT EXISTS payment_refunds (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    order_id BIGINT NOT NULL REFERENCES payment_orders (id) ON DELETE CASCADE,
    amount_minor BIGINT NOT NULL CHECK (amount_minor > 0),
    reason VARCHAR(500) NOT NULL,
    staff_id INTEGER REFERENCES users (id) ON DELETE SET NULL,
    -- 'sent' means that the gateway took it; the order's record knows the rest.
    state TEXT NOT NULL DEFAULT 'requested' CHECK (state IN ('requested', 'sent', 'failed')),
    attempts INTEGER NOT NULL DEFAULT 0,
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_error TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_payment_refunds_order ON payment_refunds (order_id);
CREATE INDEX IF NOT EXISTS idx_payment_refunds_open
    ON payment_refunds (next_attempt_at) WHERE state = 'requested';

-- One comparison per gateway and day.
CREATE TABLE IF NOT EXISTS payment_reconciliations (
    provider TEXT NOT NULL,
    day DATE NOT NULL,
    -- Orders up to this id are compared.
    done_through BIGINT NOT NULL DEFAULT 0,
    checked INTEGER NOT NULL DEFAULT 0,
    -- Confirmed payments whose notice was lost.
    completed INTEGER NOT NULL DEFAULT 0,
    failed INTEGER NOT NULL DEFAULT 0,
    started_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at TIMESTAMPTZ,
    PRIMARY KEY (provider, day)
);

CREATE TABLE IF NOT EXISTS payment_differences (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    provider TEXT NOT NULL,
    order_id BIGINT REFERENCES payment_orders (id) ON DELETE CASCADE,
    -- For a payment that belongs to no order: the gateway's id.
    subject VARCHAR(255) NOT NULL,
    kind TEXT NOT NULL,
    detail JSONB NOT NULL DEFAULT '{}',
    found_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    resolved_at TIMESTAMPTZ,
    resolved_by INTEGER REFERENCES users (id) ON DELETE SET NULL,
    resolution VARCHAR(500)
);
CREATE UNIQUE INDEX IF NOT EXISTS payment_differences_open
    ON payment_differences (provider, subject, kind) WHERE resolved_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_payment_differences_order ON payment_differences (order_id);

-- Report files of a gateway that were compared (Adyen).
CREATE TABLE IF NOT EXISTS payment_reports (
    provider TEXT NOT NULL,
    name VARCHAR(200) NOT NULL,
    -- NULL: downloaded by the scheduler.
    staff_id INTEGER REFERENCES users (id) ON DELETE SET NULL,
    lines INTEGER NOT NULL,
    changed INTEGER NOT NULL,
    unknown INTEGER NOT NULL,
    imported_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (provider, name)
);
