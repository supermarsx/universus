-- Prometheus asks every few seconds how much work waits (OPS-003). These make
-- the questions cheap that no index answered yet.

-- Paid, and the player has got nothing. Normally empty.
CREATE INDEX IF NOT EXISTS idx_payment_orders_paid_not_credited
    ON payment_orders (id) WHERE status = 'paid' AND credited = 0;
CREATE INDEX IF NOT EXISTS idx_payment_refunds_failed
    ON payment_refunds (id) WHERE state = 'failed';
CREATE INDEX IF NOT EXISTS idx_antiabuse_findings_open
    ON antiabuse_findings (id) WHERE verdict IS NULL;
CREATE INDEX IF NOT EXISTS idx_privacy_retention_runs_system
    ON privacy_retention_runs (created_at DESC) WHERE actor_type = 'system';
CREATE INDEX IF NOT EXISTS idx_payment_reconciliations_finished
    ON payment_reconciliations (finished_at DESC) WHERE finished_at IS NOT NULL;
