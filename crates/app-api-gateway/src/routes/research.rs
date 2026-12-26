use axum::extract::{rejection::JsonRejection, Path, Query};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use game_economy::{Building, Cost, Requirement, Technology, Unit};
use platform_db::{
    rules_display_name, Database, GameplayCompletionKind, GameplayOrderContext, GameplayQueueRow,
    OrderPlace,
};
use serde::{Deserialize, Serialize};

use super::gameplay::{
    camel_case, catalog_error, current_level, map_order_error, map_write_error, new_order,
    parse_research, planet_buildings, research_quote, stored, CancelledOrderPayload, CatalogError,
    GatewayGameplayError,
};
use crate::auth_guard::AuthUser;
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::refusals;
use crate::response::{bad_request, conflict, not_found, service_unavailable, success};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ResearchLevel {
    tech_id: &'static str,
    name: String,
    level: i32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ResearchQueueItem {
    queue_id: String,
    planet_id: String,
    tech_id: String,
    level_target: i32,
    finishes_in_seconds: i64,
    /// `paused` in vacation.
    status: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ResearchCost {
    planet_id: String,
    tech_id: String,
    next_level: i32,
    metal: i64,
    crystal: i64,
    deuterium: i64,
    energy_required: i64,
    time_seconds: i64,
    /// Includes laboratories linked by the research network.
    laboratory_level: i32,
    levels: Vec<ResearchLevelPrice>,
}

#[derive(Debug, Serialize)]
struct ResearchLevelPrice {
    level: i32,
    cost: Cost,
    seconds: i64,
    effects: std::collections::BTreeMap<&'static str, f64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResearchStartRequest {
    #[serde(alias = "technology_type", alias = "techId")]
    technology_type: String,
    /// The same order sent again with the same key is carried out once.
    #[serde(default)]
    command_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ResearchStartResponse {
    queue_id: String,
    planet_id: String,
    technology_type: String,
    level_target: i32,
    finishes_in_seconds: i64,
    queued: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TechTreeQuery {
    planet_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TechTreePayload {
    planet_id: String,
    nodes: Vec<TechTreeNode>,
}

#[derive(Debug, Serialize)]
struct TechTreeNode {
    id: String,
    name: String,
    /// `building`, `technology` or `unit`.
    kind: &'static str,
    /// `None` for units, which have no level.
    level: Option<i32>,
    requirements: Vec<TechTreeRequirement>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TechTreeRequirement {
    id: String,
    name: String,
    level: i32,
    current_level: i32,
    met: bool,
}

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/research", ActorPolicy::Player),
    rule!("POST", "/api/research/:tech_id/cost", ActorPolicy::Player),
    rule!("GET", "/api/research/costs", ActorPolicy::Player),
    rule!("GET", "/api/research/queue", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/research/queue/:order_id/cancel",
        ActorPolicy::Player
    ),
    rule!("POST", "/api/research/start", ActorPolicy::Player),
    rule!("GET", "/api/research/tech-tree", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/research", get(list_research_handler))
        .route("/api/research/queue", get(research_queue_handler))
        .route(
            "/api/research/queue/:order_id/cancel",
            post(cancel_research_handler),
        )
        .route("/api/research/:tech_id/cost", post(research_cost_handler))
        .route("/api/research/costs", get(research_costs_handler))
        .route("/api/research/start", post(research_start_handler))
        .route("/api/research/tech-tree", get(tech_tree_handler))
}

async fn list_research_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    match database.gameplay_research_for_user(&user.user_id).await {
        Ok(Some(research)) => success(
            Technology::ALL
                .iter()
                .map(|technology| ResearchLevel {
                    tech_id: technology.key(),
                    name: rules_display_name(technology.key()),
                    level: research
                        .levels
                        .get(technology.key())
                        .copied()
                        .unwrap_or_default(),
                })
                .collect::<Vec<_>>(),
        ),
        Ok(None) => service_unavailable("Gameplay state is unavailable"),
        Err(_) => repository_unavailable(),
    }
}

async fn research_queue_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    match database
        .gameplay_research_queue_for_user(&user.user_id)
        .await
    {
        Ok(queue) => success(
            queue
                .into_iter()
                .map(|item| ResearchQueueItem {
                    queue_id: item.id,
                    planet_id: item.planet_id,
                    tech_id: parse_research(&item.item_type)
                        .map(Technology::key)
                        .unwrap_or("unknown")
                        .to_string(),
                    level_target: item.target_level.unwrap_or_default(),
                    finishes_in_seconds: item.finishes_in_seconds,
                    status: item.status,
                })
                .collect::<Vec<_>>(),
        ),
        Err(_) => repository_unavailable(),
    }
}

async fn research_cost_handler(
    Path(tech_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(technology) = parse_research(&tech_id) else {
        return bad_request("Research technology not found");
    };
    let Some(database) = database else {
        return repository_unavailable();
    };
    let context = match load_research_context(&database, &user.user_id).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    match research_cost(&user.user_id, &context, technology) {
        Ok(cost) => success(cost),
        Err(error) => catalog_error(error),
    }
}

/// The answers of [`research_cost_handler`] for every technology, from one look
/// at the planet (RES-007). A refusal stands in the place of its technology.
async fn research_costs_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let context = match load_research_context(&database, &user.user_id).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    success(
        Technology::ALL
            .iter()
            .map(
                |technology| match research_cost(&user.user_id, &context, *technology) {
                    Ok(cost) => stored(cost),
                    Err(error) => {
                        let mut refusal = refusals::body(&error.to_string());
                        if let Some(fields) = refusal.as_object_mut() {
                            fields.remove("success");
                            fields.insert("techId".to_string(), technology.key().into());
                            fields.insert(
                                "levels".to_string(),
                                stored(research_levels(&context, *technology)),
                            );
                        }
                        refusal
                    }
                },
            )
            .collect::<Vec<_>>(),
    )
}

/// Match the building comparison: level zero through five levels ahead,
/// stopping at the first price or duration the order system cannot represent.
fn research_levels(
    context: &GameplayOrderContext,
    technology: Technology,
) -> Vec<ResearchLevelPrice> {
    let last = context.research_level(technology).saturating_add(5);
    (0..=last)
        .map_while(|level| {
            let (cost, seconds) = if level == 0 {
                (Cost::new(0, 0, 0), 0)
            } else {
                platform_db::quotes::research_level_price(context, technology, level).ok()?
            };
            Some(ResearchLevelPrice {
                level,
                cost,
                seconds,
                effects: Default::default(),
            })
        })
        .collect()
}

fn research_cost(
    user_id: &str,
    context: &GameplayOrderContext,
    technology: Technology,
) -> Result<ResearchCost, CatalogError> {
    let quote = research_quote(user_id, context, technology)?;
    Ok(ResearchCost {
        planet_id: context.planet.id.clone(),
        tech_id: quote.api_id.to_string(),
        next_level: quote.input.target_level.unwrap_or_default(),
        metal: quote.input.metal_cost,
        crystal: quote.input.crystal_cost,
        deuterium: quote.input.deuterium_cost,
        energy_required: quote.input.energy_required,
        time_seconds: quote.input.duration_seconds,
        laboratory_level: context.laboratory_level(technology),
        levels: research_levels(context, technology),
    })
}

async fn research_start_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    payload: Result<Json<ResearchStartRequest>, JsonRejection>,
) -> Response {
    let Json(input) = match payload {
        Ok(value) => value,
        Err(_) => return bad_request("Invalid research start payload"),
    };
    if input.technology_type.trim().is_empty() {
        return bad_request("Technology type is required");
    }
    let Some(technology) = parse_research(&input.technology_type) else {
        return bad_request("Research technology not found");
    };
    let Some(database) = database else {
        return repository_unavailable();
    };
    let order = ["research", technology.key()];
    let command = match new_order(
        &database,
        &user.user_id,
        input.command_id.as_deref(),
        &order,
    )
    .await
    {
        Ok(command) => command,
        Err(response) => return response,
    };
    // Research is account-global, so both quote and enqueue deliberately use
    // the same server-owned highest-lab planet. A client-supplied planet id is
    // ignored for backwards compatibility and can never select a faster lab
    // for display than the repository later charges against.
    let context = match load_research_context(&database, &user.user_id).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let quote = match research_quote(&user.user_id, &context, technology) {
        Ok(quote) => quote,
        Err(error) => return catalog_error(error),
    };
    let answer = |item: GameplayQueueRow| {
        stored(ResearchStartResponse {
            queue_id: item.id,
            planet_id: item.planet_id,
            technology_type: quote.api_id.to_string(),
            level_target: item.target_level.unwrap_or_default(),
            finishes_in_seconds: item.finishes_in_seconds,
            queued: true,
        })
    };
    match database
        .order_once(
            OrderPlace::Research,
            &quote.input,
            command.as_ref(),
            &answer,
        )
        .await
    {
        Ok(order) => success(order),
        Err(error) => gameplay_error(
            map_order_error(error, &context.planet, &quote.input),
            "Planet not found",
        ),
    }
}

async fn cancel_research_handler(
    Path(order_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    match database
        .gameplay_cancel_order(
            GameplayCompletionKind::Research,
            &user.user_id,
            None,
            &order_id,
        )
        .await
    {
        Ok(order) => success(CancelledOrderPayload::from(order)),
        Err(error) => gameplay_error(map_write_error(error), "Order not found"),
    }
}

async fn load_research_context(
    database: &Database,
    user_id: &str,
) -> Result<GameplayOrderContext, Response> {
    database
        .gameplay_research_context(user_id)
        .await
        .map_err(|_| repository_unavailable())?
        .ok_or_else(|| not_found("A planet is required"))
}

/// Everything that can be built or researched and what it needs, from the
/// rules that also check orders (RES-006). `planetId` selects the planet whose
/// buildings count as reached; without it, the one research runs on.
async fn tech_tree_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    Query(query): Query<TechTreeQuery>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let context = match query.planet_id {
        Some(planet_id) => match database
            .gameplay_order_context(&user.user_id, &planet_id)
            .await
        {
            Ok(Some(context)) => context,
            Ok(None) => return not_found("Planet not found"),
            Err(_) => return repository_unavailable(),
        },
        None => match load_research_context(&database, &user.user_id).await {
            Ok(context) => context,
            Err(response) => return response,
        },
    };
    let node = |key: &'static str, kind, level, requirements: &[Requirement]| TechTreeNode {
        id: camel_case(key).to_string(),
        name: rules_display_name(key),
        kind,
        level,
        requirements: requirements
            .iter()
            .map(|requirement| requirement_payload(&context, *requirement))
            .collect(),
    };
    let nodes = planet_buildings()
        .map(|building| {
            node(
                building.key(),
                "building",
                Some(context.building_level(building)),
                building.requirements(),
            )
        })
        .chain(Technology::ALL.iter().map(|technology| {
            node(
                technology.key(),
                "technology",
                Some(context.research_level(*technology)),
                technology.requirements(),
            )
        }))
        .chain(
            Unit::ALL
                .iter()
                .map(|unit| node(unit.key(), "unit", None, unit.spec().requirements)),
        )
        .collect::<Vec<_>>();
    success(TechTreePayload {
        planet_id: context.planet.id.clone(),
        nodes,
    })
}

fn requirement_payload(
    context: &GameplayOrderContext,
    requirement: Requirement,
) -> TechTreeRequirement {
    let (key, needed): (&'static str, i32) = match requirement {
        Requirement::Building(building, level) => (Building::key(building), level),
        Requirement::Technology(technology, level) => (technology.key(), level),
    };
    let current = current_level(context, requirement);
    TechTreeRequirement {
        id: camel_case(key).to_string(),
        name: rules_display_name(key),
        level: needed,
        current_level: current,
        met: current >= needed,
    }
}

fn gameplay_error(error: GatewayGameplayError, not_found_message: &str) -> Response {
    match error {
        GatewayGameplayError::BadRequest(message) => bad_request(&message),
        GatewayGameplayError::NotFound => not_found(not_found_message),
        GatewayGameplayError::Conflict(message) => conflict(&message),
        GatewayGameplayError::Unavailable => repository_unavailable(),
    }
}

fn repository_unavailable() -> Response {
    service_unavailable("Gameplay repository is unavailable")
}
