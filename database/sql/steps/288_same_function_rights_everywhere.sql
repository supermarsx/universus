-- The rights do not depend on the way a database came here.
--
-- Step 157 gave universus_app every function of its time by name, and newer steps
-- leave a function to everybody. So it depended on the order in which steps reached
-- a database which functions had the additional entry. It gives nothing: whoever is
-- universus_app is everybody, too. Functions that not everybody may run keep theirs.
DO $$
DECLARE
    routine REGPROCEDURE;
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'universus_app') THEN
        RETURN;
    END IF;
    FOR routine IN
        SELECT entry.oid::REGPROCEDURE FROM pg_proc AS entry
        WHERE entry.pronamespace = 'public'::REGNAMESPACE AND entry.prokind = 'f'
          AND EXISTS (SELECT 1 FROM aclexplode(entry.proacl) AS given
                      WHERE given.grantee = 0 AND given.privilege_type = 'EXECUTE')
          AND EXISTS (SELECT 1 FROM aclexplode(entry.proacl) AS given
                      WHERE given.grantee = 'universus_app'::REGROLE)
        ORDER BY 1
    LOOP
        EXECUTE format('REVOKE EXECUTE ON FUNCTION %s FROM universus_app', routine);
    END LOOP;
END;
$$;
