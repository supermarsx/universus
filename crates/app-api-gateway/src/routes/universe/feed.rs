//! The account and universe always come from the verified session.
use super::*;

pub(super) async fn list(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
) -> Result<Response, Rejection> {
    let actor = actor(&user)?;
    let db = db.ok_or_else(unavailable)?;
    let universe = actor
        .universe_id
        .ok_or_else(|| unauthorized("No universe"))?;
    let mut data = db
        .universe_feed(actor, None, true)
        .await
        .map_err(fault)?
        .ok_or_else(|| not_found("Universe not found"))?;
    let row = db
        .get_universe(universe)
        .await
        .map_err(fault)?
        .ok_or_else(|| not_found("Universe not found"))?;
    data["universe"] = json!(UniverseSummary::from(row));
    Ok(success(data))
}

pub(super) async fn unread(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
) -> Result<Response, Rejection> {
    count(db, actor(&user)?, None).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Read {
    ids: Vec<String>,
}

pub(super) async fn read(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    payload: Result<Json<Read>, JsonRejection>,
) -> Result<Response, Rejection> {
    let ids = body(payload)?.ids;
    if ids.len() > 250
        || ids
            .iter()
            .any(|id| id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(bad_request("Invalid announcement IDs").into());
    }
    count(db, actor(&user)?, Some(&ids)).await
}

async fn count(
    db: Option<Database>,
    who: UniverseActor,
    ids: Option<&[String]>,
) -> Result<Response, Rejection> {
    let data = db
        .ok_or_else(unavailable)?
        .universe_feed(who, ids, false)
        .await
        .map_err(fault)?
        .ok_or_else(|| not_found("Universe not found"))?;
    Ok(success(data))
}
