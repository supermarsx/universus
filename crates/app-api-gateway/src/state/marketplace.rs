//! Marketplace listings, delegated to `game_marketplace::MarketplaceStore`.

use game_marketplace::{CreateListingInput, ListingFilters, ListingType, MarketplaceStore};

use super::{unix_timestamp, AppState};

#[derive(Clone, Debug, serde::Serialize)]
pub struct MarketplaceListingSnapshot {
    pub id: i64,
    pub user_id: i64,
    pub planet_id: i64,
    pub listing_type: String,
    pub resource_type: Option<String>,
    pub quantity: Option<i64>,
    pub price_per_unit: Option<i64>,
    pub total_price: Option<i64>,
    pub fleet_type: Option<String>,
    pub fleet_quantity: Option<i64>,
    pub wanted_type: String,
    pub wanted_amount: i64,
    pub status: String,
    pub created_at: String,
    pub completed_at: Option<String>,
    pub cancelled_at: Option<String>,
    pub buyer_id: Option<i64>,
    pub buyer_planet_id: Option<i64>,
    pub delivery_eta: Option<String>,
    pub tax_paid: i64,
}

#[derive(Clone)]
pub struct MarketplaceTransactionSnapshot {
    pub listing_id: i64,
    pub buyer_id: i64,
    pub buyer_planet_id: i64,
    pub seller_id: i64,
    pub seller_planet_id: i64,
}

#[derive(Clone)]
pub struct MarketplaceAcceptSnapshot {
    pub delivery_eta: Option<String>,
    pub transaction: MarketplaceTransactionSnapshot,
}

#[derive(Clone)]
pub struct MarketplaceListFilters {
    pub listing_type: Option<String>,
    pub resource_type: Option<String>,
    pub fleet_type: Option<String>,
    pub wanted_type: Option<String>,
    pub min: Option<i64>,
    pub max: Option<i64>,
    pub page: i64,
    pub page_size: i64,
}

#[derive(Clone)]
pub struct MarketplaceListingInput {
    pub user_id: i64,
    pub planet_id: i64,
    pub listing_type: String,
    pub resource_type: Option<String>,
    pub quantity: Option<i64>,
    pub price_per_unit: Option<i64>,
    pub total_price: Option<i64>,
    pub fleet_type: Option<String>,
    pub fleet_quantity: Option<i64>,
    pub wanted_type: String,
    pub wanted_amount: i64,
}

pub(super) fn seeded_store() -> MarketplaceStore {
    // Build marketplace store with seed data
    let mut marketplace_store = MarketplaceStore::new();
    let _ = marketplace_store.create_listing(
        CreateListingInput {
            seller_id: 501,
            seller_planet_id: 21,
            listing_type: ListingType::Resource,
            offer_resource_type: Some("metal".to_string()),
            offer_quantity: Some(40_000),
            offer_fleet_type: None,
            offer_fleet_quantity: None,
            price_per_unit: Some(3),
            total_price: Some(120_000),
            wanted_type: "crystal".to_string(),
            wanted_amount: 75_000,
        },
        "2026-02-13T20:05:00Z",
    );
    let _ = marketplace_store.create_listing(
        CreateListingInput {
            seller_id: 502,
            seller_planet_id: 22,
            listing_type: ListingType::Fleet,
            offer_resource_type: None,
            offer_quantity: None,
            offer_fleet_type: Some("cruiser".to_string()),
            offer_fleet_quantity: Some(10),
            price_per_unit: Some(8500),
            total_price: Some(85_000),
            wanted_type: "metal".to_string(),
            wanted_amount: 85_000,
        },
        "2026-02-13T20:10:00Z",
    );
    let listing_3_result = marketplace_store.create_listing(
        CreateListingInput {
            seller_id: 503,
            seller_planet_id: 25,
            listing_type: ListingType::Resource,
            offer_resource_type: Some("deuterium".to_string()),
            offer_quantity: Some(12_000),
            offer_fleet_type: None,
            offer_fleet_quantity: None,
            price_per_unit: Some(8),
            total_price: Some(96_000),
            wanted_type: "metal".to_string(),
            wanted_amount: 96_000,
        },
        "2026-02-13T19:45:00Z",
    );
    if let Ok(listing_3) = listing_3_result {
        let _ = marketplace_store.accept_listing(listing_3.id, 504, 26, "2026-02-13T20:20:00Z");
    }
    marketplace_store
}

impl AppState {
    pub fn list_marketplace_listings(
        &self,
        filters: MarketplaceListFilters,
    ) -> (Vec<MarketplaceListingSnapshot>, i64) {
        let marketplace = self.marketplace_inner.lock().expect("app state poisoned");
        let domain_filters = ListingFilters {
            listing_type: filters.listing_type.as_deref().and_then(parse_listing_type),
            resource_type: filters.resource_type.clone(),
            fleet_type: filters.fleet_type.clone(),
            wanted_type: filters.wanted_type.clone(),
            min_amount: filters.min,
            max_amount: filters.max,
            seller_id: None,
            page: filters.page,
            page_size: filters.page_size,
        };
        let (listings, total) = marketplace.list_listings(&domain_filters);
        let snapshots = listings
            .into_iter()
            .map(|l| marketplace_listing_to_snapshot(&l))
            .collect();
        (snapshots, total)
    }

    pub fn create_marketplace_listing(
        &self,
        input: MarketplaceListingInput,
    ) -> Result<MarketplaceListingSnapshot, String> {
        let mut marketplace = self.marketplace_inner.lock().expect("app state poisoned");
        let listing_type = match input.listing_type.as_str() {
            "fleet" => ListingType::Fleet,
            "technology" => ListingType::Technology,
            _ => ListingType::Resource,
        };
        let now = marketplace_timestamp(unix_timestamp());
        let listing = marketplace
            .create_listing(
                CreateListingInput {
                    seller_id: input.user_id,
                    seller_planet_id: input.planet_id,
                    listing_type,
                    offer_resource_type: input.resource_type,
                    offer_quantity: input.quantity,
                    offer_fleet_type: input.fleet_type,
                    offer_fleet_quantity: input.fleet_quantity,
                    price_per_unit: input.price_per_unit,
                    total_price: input.total_price,
                    wanted_type: input.wanted_type,
                    wanted_amount: input.wanted_amount,
                },
                &now,
            )
            .map_err(|error| error.to_string())?;
        Ok(marketplace_listing_to_snapshot(&listing))
    }

    pub fn accept_marketplace_listing(
        &self,
        buyer_id: i64,
        listing_id: i64,
        buyer_planet_id: i64,
    ) -> Result<MarketplaceAcceptSnapshot, &'static str> {
        let mut marketplace = self.marketplace_inner.lock().expect("app state poisoned");
        let now = marketplace_timestamp(unix_timestamp());
        match marketplace.accept_listing(listing_id, buyer_id, buyer_planet_id, &now) {
            Ok(transaction) => Ok(MarketplaceAcceptSnapshot {
                delivery_eta: None,
                transaction: MarketplaceTransactionSnapshot {
                    listing_id: transaction.listing_id,
                    buyer_id: transaction.buyer_id,
                    buyer_planet_id: transaction.buyer_planet_id,
                    seller_id: transaction.seller_id,
                    seller_planet_id: transaction.seller_planet_id,
                },
            }),
            Err(game_marketplace::MarketplaceError::NotFound) => Err("Listing not found"),
            Err(game_marketplace::MarketplaceError::NotActive) => Err("Listing is not active"),
            Err(game_marketplace::MarketplaceError::OwnListing) => {
                Err("Cannot accept your own listing")
            }
            Err(_) => Err("Marketplace error"),
        }
    }

    pub fn cancel_marketplace_listing(
        &self,
        user_id: i64,
        listing_id: i64,
    ) -> Result<(), &'static str> {
        let mut marketplace = self.marketplace_inner.lock().expect("app state poisoned");
        let now = marketplace_timestamp(unix_timestamp());
        match marketplace.cancel_listing(listing_id, user_id, &now) {
            Ok(_) => Ok(()),
            Err(game_marketplace::MarketplaceError::NotFound) => Err("Listing not found"),
            Err(game_marketplace::MarketplaceError::NotOwner) => Err("You do not own this listing"),
            Err(game_marketplace::MarketplaceError::NotActive) => Err("Listing is not active"),
            Err(_) => Err("Marketplace error"),
        }
    }

    pub fn list_marketplace_user_listings(&self, user_id: i64) -> Vec<MarketplaceListingSnapshot> {
        let marketplace = self.marketplace_inner.lock().expect("app state poisoned");
        let mut listings = marketplace
            .user_listings(user_id)
            .into_iter()
            .map(|l| marketplace_listing_to_snapshot(&l))
            .collect::<Vec<_>>();
        listings.sort_by(|left, right| right.created_at.cmp(&left.created_at));
        listings
    }

    pub fn list_marketplace_user_history(&self, user_id: i64) -> Vec<MarketplaceListingSnapshot> {
        // The old code returned completed listings where user was buyer or seller.
        // The domain crate's user_history returns Transactions, not listings.
        // We need to get all listings and filter for completed ones involving the user.
        let marketplace = self.marketplace_inner.lock().expect("app state poisoned");

        // Use list_listings with no filters to get all, then filter
        let all_filters = ListingFilters {
            listing_type: None,
            resource_type: None,
            fleet_type: None,
            wanted_type: None,
            min_amount: None,
            max_amount: None,
            seller_id: None,
            page: 1,
            page_size: 10_000,
        };
        let (all_listings, _) = marketplace.list_listings(&all_filters);
        // Also get user listings to find completed ones where user is seller
        let user_listings = marketplace.user_listings(user_id);

        let mut result: Vec<MarketplaceListingSnapshot> = Vec::new();
        // Combine: completed listings where user is seller
        for listing in &user_listings {
            if format!("{:?}", listing.status).to_lowercase() == "completed" {
                result.push(marketplace_listing_to_snapshot(listing));
            }
        }
        // Completed listings where user is buyer (from all active/completed listings)
        for listing in &all_listings {
            if format!("{:?}", listing.status).to_lowercase() == "completed"
                && listing.buyer_id == Some(user_id)
                && listing.seller_id != user_id
            {
                result.push(marketplace_listing_to_snapshot(listing));
            }
        }

        result.sort_by(|left, right| right.created_at.cmp(&left.created_at));
        result.truncate(100);
        result
    }

    pub fn get_marketplace_listing(&self, listing_id: i64) -> Option<MarketplaceListingSnapshot> {
        let marketplace = self.marketplace_inner.lock().expect("app state poisoned");
        marketplace
            .get_listing(listing_id)
            .map(marketplace_listing_to_snapshot)
    }
}

/// Convert a `game_marketplace::MarketplaceListing` to our snapshot type.
fn marketplace_listing_to_snapshot(
    listing: &game_marketplace::MarketplaceListing,
) -> MarketplaceListingSnapshot {
    MarketplaceListingSnapshot {
        id: listing.id,
        user_id: listing.seller_id,
        planet_id: listing.seller_planet_id,
        listing_type: format!("{:?}", listing.listing_type).to_lowercase(),
        resource_type: listing.offer_resource_type.clone(),
        quantity: listing.offer_quantity,
        price_per_unit: listing.price_per_unit,
        total_price: listing.total_price,
        fleet_type: listing.offer_fleet_type.clone(),
        fleet_quantity: listing.offer_fleet_quantity,
        wanted_type: listing.wanted_type.clone(),
        wanted_amount: listing.wanted_amount,
        status: format!("{:?}", listing.status).to_lowercase(),
        created_at: listing.created_at.clone(),
        completed_at: listing.completed_at.clone(),
        cancelled_at: listing.cancelled_at.clone(),
        buyer_id: listing.buyer_id,
        buyer_planet_id: listing.buyer_planet_id,
        delivery_eta: listing.delivery_eta.clone(),
        tax_paid: listing.tax_paid,
    }
}

fn parse_listing_type(s: &str) -> Option<ListingType> {
    match s {
        "resource" => Some(ListingType::Resource),
        "fleet" => Some(ListingType::Fleet),
        "technology" => Some(ListingType::Technology),
        _ => None,
    }
}

fn marketplace_timestamp(timestamp: i64) -> String {
    let seconds = (timestamp % 60).abs();
    format!("2026-02-13T20:{:02}:00Z", seconds)
}
