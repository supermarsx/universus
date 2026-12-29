-- All transfer amounts are metal equivalents. Price weights use hundredths
-- of metal, so sending one crystal many times never rounds its value down.
INSERT INTO config_parameters
 (category_id,parameter_key,parameter_name,description,data_type,current_value,default_value,
  min_value,max_value,validation_rules,is_public,is_editable)
SELECT category_id,'fair_play.transfer_' || name,label,help,
       CASE WHEN minimum IS NULL THEN 'boolean' ELSE 'number' END,
       initial,initial,minimum,maximum,
       CASE WHEN minimum IS NOT NULL THEN '{"integer":true}'::jsonb END,FALSE,TRUE
FROM config_categories CROSS JOIN (VALUES
 ('enabled','Monitor resource transports','Apply the transport rules to direct deliveries between players.','false',NULL,NULL),
 ('observe_only','Observe transfers only','Record violations at delivery without refusing transports.','true',NULL,NULL),
 ('alliance_exempt','Exempt alliance members','Exclude direct transfers between members of the same alliance.','false',NULL,NULL),
 ('push_limit','Pushing allowance','Net gifts from a lower-ranked player to a higher-ranked one per return window. Zero permits no gifts.','0',0,1000000000),
 ('pull_limit','Pulling allowance','Net gifts from a higher-ranked player to a lower-ranked one per return window. Zero permits no gifts.','1000000',0,1000000000),
 ('return_hours','Return window','Hours to repay excess value before a loan becomes overdue.','24',1,720),
 ('loan_limit','Loan allowance','Additional repayable value per pair above the gift allowance. Zero disables loans.','0',0,1000000000),
 ('weekly_limit','Weekly transfer limit','Net value sent to all other players in seven days. Zero removes this cap.','0',0,1000000000),
 ('embargo_hours','Opening embargo','Hours after universe launch before players may send gifts or loans. Zero disables the embargo.','0',0,8760),
 ('crystal_percent','Crystal value','Value of crystal relative to metal in percent.','150',1,1000),
 ('deuterium_percent','Deuterium value','Value of deuterium relative to metal in percent.','300',1,1000)
) settings(name,label,help,initial,minimum,maximum)
WHERE category_name='fair_play' ON CONFLICT(parameter_key) DO NOTHING;

-- One receipt per successful delivery. Fleet housekeeping must not clear
-- a loan or a rolling allowance. Repayment consumes each receipt only once.
CREATE TABLE fair_play_transfers (
    fleet_id INTEGER PRIMARY KEY,
    universe_id BIGINT NOT NULL REFERENCES universes(id),
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    recipient_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    delivered_at TIMESTAMPTZ NOT NULL,
    return_by TIMESTAMPTZ NOT NULL,
    direction TEXT NOT NULL CHECK (direction IN ('push','pull')),
    value_cents BIGINT NOT NULL CHECK (value_cents > 0),
    outstanding_cents BIGINT NOT NULL CHECK (outstanding_cents BETWEEN 0 AND value_cents),
    loan_cents BIGINT NOT NULL CHECK (loan_cents BETWEEN 0 AND outstanding_cents),
    observed TEXT,
    CHECK (user_id <> recipient_id)
);
CREATE INDEX transfer_outgoing ON fair_play_transfers (universe_id,user_id,delivered_at)
    WHERE outstanding_cents > 0;
CREATE INDEX transfer_returns ON fair_play_transfers (universe_id,recipient_id,user_id,return_by)
    WHERE outstanding_cents > 0;
CREATE INDEX transfer_violations ON fair_play_transfers (universe_id,delivered_at)
    WHERE observed IS NOT NULL;
