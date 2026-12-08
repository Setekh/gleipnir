use crate::Inventory;
use std::fmt;

/// A summary of the stock, as printed at closing time.
pub struct Report<'a> {
    pub inventory: &'a Inventory,
    pub low_below: u32,
}

impl fmt::Display for Report<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let total = self.inventory.total_value();
        writeln!(f, "Stock worth ${}.{:02}", total / 100, total % 100)?;
        for item in self.inventory.to_reorder(self.low_below) {
            writeln!(f, "  reorder {} ({} left)", item.name, item.quantity)?;
        }
        Ok(())
    }
}
