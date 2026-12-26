-- No event log, visitor identifier, session, exact time, URL or free text.
CREATE TABLE IF NOT EXISTS analytics_page_counts (
    universe_id BIGINT NOT NULL REFERENCES universes(id) ON DELETE CASCADE,
    day DATE NOT NULL,
    page TEXT NOT NULL CHECK (page IN (
        'overview','buildings','research','shipyard','defences','fleet','galaxy',
        'moons','missiles','reports','vacation','simulator','leaderboard','achievements',
        'messages','chat','marketplace','shop','matrix-shop','notifications','alliance',
        'alliance-find','alliance-treasury','alliance-depot','alliance-wars',
        'alliance-diplomacy','alliance-manage'
    )),
    views BIGINT NOT NULL CHECK (views > 0),
    PRIMARY KEY (universe_id, day, page)
);
