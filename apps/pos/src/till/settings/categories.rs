//! The shop's categories with the names to choose them by.

use pos_domain::CategoryId;
use pos_runtime::dto::CategoryDto;

/// Those in use, each under its parent: "Drinks", "Drinks › Hot drinks".
pub(super) fn named(all: &[CategoryDto]) -> Vec<(CategoryId, String)> {
    let path = |c: &CategoryDto| {
        let mut names = vec![c.name.clone()];
        let mut above = c.parent_id;
        while let Some(p) = above.and_then(|id| all.iter().find(|p| p.category_id == id)) {
            names.push(p.name.clone());
            // Three levels at most; a ring of them ends here too.
            above = p.parent_id.filter(|_| names.len() < 5);
        }
        names.reverse();
        names.join(" › ")
    };
    let mut named: Vec<(CategoryId, String)> = all
        .iter()
        .filter(|c| !c.archived)
        .map(|c| (c.category_id, path(c)))
        .collect();
    named.sort_by_key(|(_, name)| name.to_lowercase());
    named
}
