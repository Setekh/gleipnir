//! Stock keeping for a small shop: what's on the shelves, what it's worth, and what to reorder.

mod report;

pub use report::Report;

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub name: String,
    pub price_cents: u32,
    pub quantity: u32,
}

impl Item {
    pub fn new(name: &str, price_cents: u32, quantity: u32) -> Self {
        Self {
            name: name.to_string(),
            price_cents,
            quantity,
        }
    }

    /// What the item's stock is worth, in cents.
    pub fn value(&self) -> u64 {
        self.price_cents as u64 * self.quantity as u64
    }
}

#[derive(Debug, Default)]
pub struct Inventory {
    items: Vec<Item>,
}

impl Inventory {
    /// Adds stock, to the item of the same name if there's one.
    pub fn add(&mut self, item: Item) {
        match self.items.iter_mut().find(|i| i.name == item.name) {
            Some(existing) => existing.quantity += item.quantity,
            None => self.items.push(item),
        }
    }

    pub fn total_value(&self) -> u64 {
        let mut total = 0;
        for item in &self.items {
            let value = item.value();
            total += value;
        }
        total
    }

    /// The items running low, the most expensive first.
    pub fn to_reorder(&self, below: u32) -> Vec<&Item> {
        let mut low: Vec<&Item> = self.items.iter().filter(|i| i.quantity < below).collect();
        low.sort_by_key(|i| std::cmp::Reverse(i.price_cents));
        low
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stocked() -> Inventory {
        let mut inventory = Inventory::default();
        inventory.add(Item::new("lantern", 1_250, 4));
        inventory.add(Item::new("rope", 300, 12));
        inventory.add(Item::new("compass", 4_000, 1));
        inventory
    }

    #[test]
    fn totals_every_item() {
        let inventory = stocked();
        assert_eq!(inventory.total_value(), 12_600);
    }

    #[test]
    fn merges_stock_of_the_same_item() {
        let mut inventory = stocked();
        inventory.add(Item::new("rope", 300, 3));
        assert_eq!(inventory.items.len(), 3);
        assert_eq!(inventory.items[1].quantity, 15);
    }

    #[test]
    fn reorders_what_runs_low() {
        let inventory = stocked();
        let names: Vec<&str> = inventory.to_reorder(5).iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["compass", "lantern", "rope"]);
    }
}
