//! Schema readiness checks.

use std::collections::BTreeMap;

use crate::{Database, DbResult};

impl Database {
    /// Verify every table, column, index, and integer width required by this
    /// repository. No schema is created from a request path.
    pub async fn gameplay_repository_ready(&self) -> DbResult<()> {
        self.account_repository_ready().await?;
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let row = client
            .query_one(
                "SELECT
                    to_regclass('public.planets') IS NOT NULL
                    AND to_regclass('public.research') IS NOT NULL
                    AND to_regclass('public.construction_queue') IS NOT NULL
                    AND to_regclass('public.research_queue') IS NOT NULL
                    AND to_regclass('public.shipyard_queue') IS NOT NULL
                    AND to_regclass('public.universes') IS NOT NULL
                    AND to_regclass('public.player_scores') IS NOT NULL
                    AND to_regclass('public.planets_universe_coordinates_unique') IS NOT NULL
                    AND to_regclass('public.uq_construction_queue_active_planet') IS NOT NULL
                    AND to_regclass('public.uq_research_queue_active_user') IS NOT NULL
                    AND to_regclass('public.uq_shipyard_queue_active_planet') IS NOT NULL
                    AND to_regclass('public.uq_construction_queue_active_moon') IS NOT NULL
                    AND to_regclass('public.uq_shipyard_queue_active_moon') IS NOT NULL
                    AND EXISTS (
                        SELECT 1
                        FROM information_schema.columns
                        WHERE table_schema = 'public' AND table_name = 'users'
                          AND column_name = 'universe_id' AND data_type = 'bigint'
                          AND is_nullable = 'NO'
                    )
                    AND EXISTS (
                        SELECT 1
                        FROM information_schema.columns
                        WHERE table_schema = 'public' AND table_name = 'planets'
                          AND column_name = 'universe_id' AND data_type = 'bigint'
                          AND is_nullable = 'NO'
                    )
                    AND (
                        SELECT COUNT(*) = 33
                        FROM information_schema.columns
                        WHERE table_schema = 'public' AND table_name = 'planets'
                          AND column_name IN (
                            'metal_mine', 'crystal_mine', 'deuterium_synthesizer',
                            'solar_plant', 'fusion_reactor', 'metal_storage',
                            'crystal_storage', 'deuterium_tank', 'robotics_factory',
                            'shipyard', 'research_lab', 'nanite_factory', 'terraformer',
                            'missile_silo', 'alliance_depot', 'space_dock',
                            'small_cargo', 'large_cargo', 'light_fighter', 'heavy_fighter',
                            'cruiser', 'battleship', 'battlecruiser', 'bomber', 'destroyer',
                            'deathstar', 'recycler', 'espionage_probe', 'solar_satellite',
                            'colony_ship', 'salvager', 'surveyor', 'excavator'
                          )
                    )
                    AND (
                        SELECT COUNT(*) = 16
                        FROM information_schema.columns
                        WHERE table_schema = 'public' AND table_name = 'research'
                          AND column_name IN (
                            'energy_technology', 'laser_technology', 'ion_technology',
                            'hyperspace_technology', 'plasma_technology', 'combustion_drive',
                            'impulse_drive', 'hyperspace_drive', 'espionage_technology',
                            'computer_technology', 'astrophysics',
                            'intergalactic_research_network', 'graviton_technology',
                            'weapons_technology', 'shielding_technology', 'armor_technology'
                          )
                    )
                    AND (
                        SELECT COUNT(*) = 12
                        FROM information_schema.columns
                        WHERE table_schema = 'public'
                          AND table_name IN (
                            'construction_queue', 'research_queue', 'shipyard_queue'
                          )
                          AND column_name IN (
                            'energy_required', 'status', 'completed_at',
                            'processing_started_at'
                          )
                    )
                    AND (
                        SELECT COUNT(*) = 20
                        FROM information_schema.columns
                        WHERE table_schema = 'public'
                          AND data_type = 'bigint'
                          AND (
                            (table_name = 'planets' AND column_name IN (
                              'small_cargo', 'large_cargo', 'light_fighter', 'heavy_fighter',
                              'cruiser', 'battleship', 'battlecruiser', 'bomber', 'destroyer',
                              'deathstar', 'recycler', 'espionage_probe', 'solar_satellite',
                              'colony_ship', 'salvager', 'surveyor', 'excavator'
                            )) OR (table_name = 'moons' AND column_name IN ('salvager', 'surveyor'))
                              OR (table_name = 'shipyard_queue' AND column_name = 'quantity')
                          )
                    )
                    AND (
                        SELECT COUNT(*) = 10
                        FROM information_schema.columns
                        WHERE table_schema = 'public' AND table_name = 'planets'
                          AND column_name IN (
                            'rocket_launcher', 'light_laser', 'heavy_laser', 'gauss_cannon',
                            'ion_cannon', 'plasma_turret', 'small_shield_dome',
                            'large_shield_dome', 'anti_ballistic_missile',
                            'interplanetary_missile'
                          )
                    )
                    AND (
                        SELECT COUNT(*) = 17
                        FROM information_schema.columns
                        WHERE table_schema = 'public'
                          AND ((table_name IN (
                                  'construction_queue', 'research_queue', 'shipyard_queue'
                                ) AND column_name IN (
                                  'attempts', 'next_attempt_at', 'failure_reason',
                                  'refund_state', 'refunded_at'
                                ))
                            OR (table_name = 'shipyard_queue' AND column_name IN (
                                  'delivered_quantity', 'next_unit_at'
                                )))
                    )
                    AND (
                        SELECT COUNT(*) = 3
                        FROM information_schema.columns
                        WHERE table_schema = 'public' AND table_name = 'player_scores'
                          AND column_name IN (
                            'economy_remainder', 'research_remainder', 'military_remainder'
                          )
                    )
                    AND (
                        SELECT COUNT(*) = 5
                        FROM information_schema.columns
                        WHERE table_schema = 'public' AND table_name = 'planets'
                          AND is_nullable = 'NO'
                          AND column_name IN (
                            'fields_base', 'temperature', 'temperature_min',
                            'visual_archetype', 'visual_seed'
                          )
                    )
                    AND (
                        SELECT COUNT(*) = 4
                        FROM information_schema.columns
                        WHERE table_schema = 'public'
                          AND ((column_name = 'paused_at' AND table_name IN (
                                  'construction_queue', 'research_queue', 'shipyard_queue'
                                ))
                            OR (table_name = 'research_queue'
                                AND column_name = 'linked_planet_ids'))
                    )
                    AND EXISTS (
                        SELECT 1 FROM pg_trigger
                        WHERE tgname = 'planets_fill_traits' AND tgenabled <> 'D'
                          AND tgrelid = to_regclass('public.planets')
                    )
                    AND (
                        SELECT COUNT(*) = 2 FROM pg_trigger
                        WHERE tgenabled <> 'D' AND tgname IN (
                            'config_parameters_production_history', 'universes_production_history'
                        )
                    )
                    AND EXISTS (
                        SELECT 1 FROM information_schema.columns
                        WHERE table_schema = 'public' AND table_name = 'construction_queue'
                          AND column_name = 'paid'
                    )
                    AND to_regclass('public.gameplay_modifiers') IS NOT NULL
                    AND to_regclass('public.space_dock_wrecks') IS NOT NULL AS ready",
                &[],
            )
            .await
            .map_err(|error| error.to_string())?;
        if !row.get::<_, bool>("ready") {
            return Err(
                "durable gameplay schema is missing; run ordered database migrations".to_string(),
            );
        }
        validate_gameplay_schema_definitions(&client).await
    }
}

async fn validate_gameplay_schema_definitions(client: &tokio_postgres::Client) -> DbResult<()> {
    let resource_columns = client
        .query(
            "SELECT column_name, data_type, is_nullable
             FROM information_schema.columns
             WHERE table_schema = 'public' AND table_name = 'planets'
               AND column_name IN (
                 'last_resource_update',
                 'energy',
                 'metal_production_remainder',
                 'crystal_production_remainder',
                 'deuterium_production_remainder'
               )",
            &[],
        )
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|row| {
            (
                row.get::<_, String>("column_name"),
                (
                    row.get::<_, String>("data_type"),
                    row.get::<_, String>("is_nullable"),
                ),
            )
        })
        .collect::<BTreeMap<_, _>>();
    for remainder in [
        "metal_production_remainder",
        "crystal_production_remainder",
        "deuterium_production_remainder",
    ] {
        match resource_columns.get(remainder) {
            Some((data_type, nullable)) if data_type == "double precision" && nullable == "NO" => {}
            _ => {
                return Err(format!(
                    "required gameplay resource remainder column is missing or invalid: {remainder}"
                ));
            }
        }
    }
    if !matches!(
        resource_columns.get("energy"),
        Some((data_type, nullable)) if data_type == "bigint" && nullable == "NO"
    ) {
        return Err("planets.energy must be a non-nullable BIGINT".to_string());
    }
    if !matches!(
        resource_columns.get("last_resource_update"),
        Some((data_type, nullable))
            if data_type == "timestamp with time zone" && nullable == "NO"
    ) {
        return Err(
            "last_resource_update must be a non-nullable timestamp with time zone".to_string(),
        );
    }

    let index_rows = client
        .query(
            "SELECT indexname, indexdef
             FROM pg_indexes
             WHERE schemaname = 'public'
               AND tablename IN ('planets', 'construction_queue', 'research_queue',
                                 'shipyard_queue')",
            &[],
        )
        .await
        .map_err(|error| error.to_string())?;
    let indexes = index_rows
        .into_iter()
        .map(|row| {
            (
                row.get::<_, String>("indexname"),
                row.get::<_, String>("indexdef").to_ascii_lowercase(),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let required_indexes: [(&str, &[&str]); 9] = [
        (
            "planets_universe_coordinates_unique",
            &[
                "create unique index",
                "universe_id",
                "galaxy",
                "system",
                "position",
            ],
        ),
        (
            "uq_construction_queue_active_planet",
            &[
                "create unique index",
                "(planet_id)",
                "location_type",
                "'planet'",
                "status",
                "'queued'",
                "'processing'",
            ],
        ),
        (
            "uq_research_queue_active_user",
            &[
                "create unique index",
                "(user_id)",
                "status",
                "'queued'",
                "'processing'",
            ],
        ),
        (
            "uq_shipyard_queue_active_planet",
            &[
                "create unique index",
                "(planet_id)",
                "location_type",
                "'planet'",
                "status",
                "'queued'",
                "'processing'",
            ],
        ),
        (
            "uq_construction_queue_active_moon",
            &[
                "create unique index",
                "(moon_id)",
                "location_type",
                "'moon'",
                "status",
                "'queued'",
                "'processing'",
            ],
        ),
        (
            "uq_shipyard_queue_active_moon",
            &[
                "create unique index",
                "(moon_id)",
                "location_type",
                "'moon'",
                "status",
                "'queued'",
                "'processing'",
            ],
        ),
        (
            "idx_construction_queue_due",
            &[
                "(end_time, id)",
                "location_type",
                "'planet'",
                "status",
                "'queued'",
            ],
        ),
        (
            "idx_research_queue_due",
            &["(end_time, id)", "status", "'queued'"],
        ),
        (
            "idx_shipyard_queue_due",
            &[
                "(end_time, id)",
                "location_type",
                "'planet'",
                "status",
                "'queued'",
            ],
        ),
    ];
    for (name, tokens) in required_indexes {
        let Some(definition) = indexes.get(name) else {
            return Err(format!("required gameplay index is missing: {name}"));
        };
        if !definition_contains_all(definition, tokens) {
            return Err(format!(
                "gameplay index has an unexpected column or predicate definition: {name}"
            ));
        }
    }

    let constraint_rows = client
        .query(
            "SELECT c.conname, pg_get_constraintdef(c.oid) AS definition, c.convalidated
             FROM pg_constraint c
             JOIN pg_class t ON t.oid = c.conrelid
             JOIN pg_namespace n ON n.oid = t.relnamespace
             WHERE n.nspname = 'public'
               AND t.relname IN (
                 'planets', 'construction_queue', 'research_queue', 'shipyard_queue'
               )",
            &[],
        )
        .await
        .map_err(|error| error.to_string())?;
    let constraints = constraint_rows
        .into_iter()
        .map(|row| {
            (
                row.get::<_, String>("conname"),
                (
                    row.get::<_, String>("definition").to_ascii_lowercase(),
                    row.get::<_, bool>("convalidated"),
                ),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let required_constraints: [(&str, &[&str]); 11] = [
        (
            "planets_metal_production_remainder_valid",
            &["metal_production_remainder", ">=", "<"],
        ),
        (
            "planets_crystal_production_remainder_valid",
            &["crystal_production_remainder", ">=", "<"],
        ),
        (
            "planets_deuterium_production_remainder_valid",
            &["deuterium_production_remainder", ">=", "<"],
        ),
        (
            "construction_queue_level_positive",
            &["status", "queued", "processing", "level", "> 0"],
        ),
        (
            "research_queue_level_positive",
            &["status", "queued", "processing", "level", "> 0"],
        ),
        (
            "shipyard_queue_quantity_positive",
            &["status", "queued", "processing", "quantity", "> 0"],
        ),
        (
            "construction_queue_status_valid",
            &[
                "status",
                "legacy_unclassified",
                "stale_processing",
                "waiting",
            ],
        ),
        (
            "research_queue_status_valid",
            &["status", "legacy_unclassified", "stale_processing"],
        ),
        (
            "shipyard_queue_status_valid",
            &[
                "status",
                "legacy_unclassified",
                "stale_processing",
                "waiting",
            ],
        ),
        (
            "construction_queue_active_location_valid",
            &["status", "location_type", "planet_id", "moon_id"],
        ),
        (
            "shipyard_queue_active_location_valid",
            &["status", "location_type", "planet_id", "moon_id"],
        ),
    ];
    for (name, tokens) in required_constraints {
        let Some((definition, validated)) = constraints.get(name) else {
            return Err(format!("required gameplay constraint is missing: {name}"));
        };
        if !validated || !definition_contains_all(definition, tokens) {
            return Err(format!(
                "gameplay constraint is unvalidated or has an unexpected definition: {name}"
            ));
        }
    }
    Ok(())
}

fn definition_contains_all(definition: &str, tokens: &[&str]) -> bool {
    tokens.iter().all(|token| definition.contains(token))
}
