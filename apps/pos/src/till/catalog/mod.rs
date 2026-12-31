//! Products and the categories they are kept in.

mod categories;
mod deals;
mod draft;
mod editor;
mod import;
mod labels;
mod look;
mod many;
mod products;

pub use categories::categories;
pub use deals::deals;
pub use editor::{Opening, editor};
pub use import::import;
pub use labels::labels;
pub use products::products;

use pos_domain::CategoryId;
use pos_runtime::dto::CategoryDto;

/// Categories in use, each under its parent and by name, with their depth (0 at the top).
fn tree(all: &[CategoryDto]) -> Vec<(CategoryDto, usize)> {
    fn under(
        all: &[CategoryDto],
        parent: Option<CategoryId>,
        depth: usize,
        out: &mut Vec<(CategoryDto, usize)>,
    ) {
        let mut here: Vec<&CategoryDto> = all
            .iter()
            .filter(|c| !c.archived && c.parent_id == parent)
            .collect();
        here.sort_by_key(|c| c.name.to_lowercase());
        for c in here {
            out.push((c.clone(), depth));
            // The runtime keeps the tree free of circles; this keeps a damaged one finite.
            if depth < 8 {
                under(all, Some(c.category_id), depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    under(all, None, 0, &mut out);
    out
}

/// The tree as choices of a picker.
fn choices(all: &[CategoryDto]) -> Vec<(String, String)> {
    tree(all)
        .into_iter()
        .map(|(c, depth)| {
            (
                c.category_id.to_string(),
                format!("{}{}", "— ".repeat(depth), c.name),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pos_domain::UuidV7Generator;

    #[test]
    fn the_tree_lists_parents_before_children_and_siblings_by_name() {
        let id = || CategoryId::generate(&UuidV7Generator);
        let (drinks, soft, old) = (id(), id(), id());
        let category = |category_id, name: &str, parent_id, archived| CategoryDto {
            icon: None,
            colour: None,
            category_id,
            parent_id,
            name: name.into(),
            archived,
            version: 1,
        };
        let all = [
            category(soft, "Soft drinks", Some(drinks), false),
            category(drinks, "Drinks", None, false),
            category(id(), "alcohol", Some(drinks), false),
            category(id(), "Fizzy", Some(soft), false),
            category(id(), "Bakery", None, false),
            category(old, "Old", None, true),
            category(id(), "Under old", Some(old), false),
        ];
        let shown: Vec<String> = choices(&all).into_iter().map(|(_, name)| name).collect();
        assert_eq!(
            shown,
            ["Bakery", "Drinks", "— alcohol", "— Soft drinks", "— — Fizzy"]
        );
    }
}
