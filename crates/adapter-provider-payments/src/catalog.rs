//! The first price list for Dark Matter packs (PAY-019).
//!
//! These are starting values. The shop stores its own editable prices; a price
//! from a client is never used.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Product {
    pub id: String,
    pub name: String,
    pub description: String,
    pub price_cents: i64,
    pub currency: String,
    pub dark_matter_amount: i64,
    pub is_active: bool,
    pub bonus_percent: Option<i32>,
}

pub fn default_product_catalog() -> Vec<Product> {
    vec![
        Product {
            id: "dm-small".to_owned(),
            name: "Small Dark Matter Pack".to_owned(),
            description: "500 units of Dark Matter".to_owned(),
            price_cents: 299,
            currency: "USD".to_owned(),
            dark_matter_amount: 500,
            is_active: true,
            bonus_percent: None,
        },
        Product {
            id: "dm-medium".to_owned(),
            name: "Medium Dark Matter Pack".to_owned(),
            description: "2500 units of Dark Matter".to_owned(),
            price_cents: 999,
            currency: "USD".to_owned(),
            dark_matter_amount: 2500,
            is_active: true,
            bonus_percent: Some(10),
        },
        Product {
            id: "dm-large".to_owned(),
            name: "Large Dark Matter Pack".to_owned(),
            description: "6500 units of Dark Matter".to_owned(),
            price_cents: 1999,
            currency: "USD".to_owned(),
            dark_matter_amount: 6500,
            is_active: true,
            bonus_percent: Some(30),
        },
        Product {
            id: "dm-premium".to_owned(),
            name: "Premium Dark Matter Pack".to_owned(),
            description: "15000 units of Dark Matter".to_owned(),
            price_cents: 3999,
            currency: "USD".to_owned(),
            dark_matter_amount: 15000,
            is_active: true,
            bonus_percent: Some(50),
        },
    ]
}

pub fn find_product(id: &str) -> Option<Product> {
    default_product_catalog().into_iter().find(|p| p.id == id)
}

pub fn active_products() -> Vec<Product> {
    default_product_catalog()
        .into_iter()
        .filter(|p| p.is_active)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_catalog_has_four_products() {
        let catalog = default_product_catalog();
        assert_eq!(catalog.len(), 4);
    }

    #[test]
    fn find_product_returns_correct_product() {
        let product = find_product("dm-large").expect("should find dm-large");
        assert_eq!(product.dark_matter_amount, 6500);
        assert_eq!(product.price_cents, 1999);
        assert_eq!(product.bonus_percent, Some(30));
    }

    #[test]
    fn find_product_returns_none_for_unknown() {
        assert!(find_product("dm-ultra").is_none());
    }

    #[test]
    fn active_products_returns_all_defaults() {
        let active = active_products();
        assert_eq!(active.len(), 4);
        assert!(active.iter().all(|p| p.is_active));
    }

    #[test]
    fn product_serialization_roundtrip() {
        let product = &default_product_catalog()[0];
        let json = serde_json::to_string(product).expect("serialize");
        let back: Product = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(product, &back);
    }
}
