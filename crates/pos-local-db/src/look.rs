//! Reading how a product looks (CAT-010): one column that any query about products can add.

use pos_application::queries::QueryError;
use pos_domain::ProductId;
use pos_domain::catalog::{Chosen, Glyph, Look, Photo, ProductType, Tint};

/// Everything the picture of product `p` depends on, as one JSON column: what was chosen on it,
/// its type, its category with that category's parents (nearest first), and its photo.
macro_rules! look_column {
    () => {
        "(SELECT json_array(p.icon, p.colour, p.product_type,
             p.product_id,
             (SELECT f.taken_at FROM product_photos f WHERE f.product_id = p.product_id),
             c1.name, c1.icon, c1.colour, c2.name, c2.icon, c2.colour, c3.name, c3.icon, c3.colour)
           FROM products same
             LEFT JOIN categories c1 ON c1.category_id = same.category_id
             LEFT JOIN categories c2 ON c2.category_id = c1.parent_id
             LEFT JOIN categories c3 ON c3.category_id = c2.parent_id
           WHERE same.product_id = p.product_id)"
    };
}
/// The same for a sold line `l`, which only remembers the product's id.
macro_rules! look_of_line {
    () => {
        concat!(
            "(SELECT ",
            crate::look::look_column!(),
            " FROM products p WHERE p.product_id = l.product_id)"
        )
    };
}
pub(crate) use {look_column, look_of_line};

type Category = (Option<String>, Option<String>, Option<String>);

/// The picture, from [`look_column`] and the name shown beside it.
pub(crate) fn look(name: &str, column: Option<&str>) -> Result<Look, QueryError> {
    let Some(column) = column else {
        return Ok(Look::from_name(name));
    };
    #[derive(serde::Deserialize)]
    struct Parts(
        Option<String>,
        Option<String>,
        String,
        ProductId,
        Option<i64>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let p: Parts = serde_json::from_str(column).map_err(|e| QueryError(e.to_string()))?;
    let chosen = |icon: Option<&str>, colour: Option<&str>| Chosen {
        icon: icon.and_then(Glyph::from_code),
        colour: colour.and_then(Tint::from_code),
    };
    let categories: [Category; 3] = [(p.5, p.6, p.7), (p.8, p.9, p.10), (p.11, p.12, p.13)];
    let categories: Vec<(&str, Chosen)> = categories
        .iter()
        .map_while(|(name, icon, colour)| {
            Some((name.as_deref()?, chosen(icon.as_deref(), colour.as_deref())))
        })
        .collect();
    let kind =
        ProductType::from_code(&p.2).ok_or_else(|| QueryError(format!("unknown product type {:?}", p.2)))?;
    Ok(Look {
        photo: p.4.map(|taken_at| Photo {
            product_id: p.3,
            taken_at,
        }),
        ..Look::of(name, kind, chosen(p.0.as_deref(), p.1.as_deref()), &categories)
    })
}
