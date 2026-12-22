-- How often a player saw an ad today is about that player, so it goes with the
-- account and does not wait for the end of the day (ADS-009, PRV). The other
-- tables of advertising hold no player.
CREATE OR REPLACE FUNCTION users_forget_ad_views()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    DELETE FROM ad_views_today WHERE user_id = NEW.id;
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS users_forget_ad_views ON users;
CREATE TRIGGER users_forget_ad_views AFTER UPDATE OF privacy_erased_at ON users
    FOR EACH ROW WHEN (OLD.privacy_erased_at IS NULL AND NEW.privacy_erased_at IS NOT NULL)
    EXECUTE FUNCTION users_forget_ad_views();
