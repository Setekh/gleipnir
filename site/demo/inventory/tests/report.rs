use inventory::{Inventory, Item, Report};

#[test]
fn the_report_lists_what_to_reorder() {
    let mut inventory = Inventory::default();
    inventory.add(Item::new("compass", 4_000, 1));
    let text = Report { inventory: &inventory, low_below: 5 }.to_string();
    assert!(text.contains("reorder compass (1 left)"));
}
