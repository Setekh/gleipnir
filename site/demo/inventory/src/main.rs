use inventory::{Inventory, Item, Report};

fn main() {
    let mut inventory = Inventory::default();
    inventory.add(Item::new("lantern", 1_250, 4));
    inventory.add(Item::new("rope", 300, 12));
    inventory.add(Item::new("compass", 4_000, 1));
    print!("{}", Report { inventory: &inventory, low_below: 5 });
}
