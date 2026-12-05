//! Shared look and widgets. GPUI provides primitives only, so everything a panel needs is here.

pub mod assets;
pub mod context_menu;
pub mod links;
pub mod list;
pub mod markdown;
pub mod progress;
pub mod text_input;
pub mod theme;
pub mod themes;

use gpui::{Pixels, ShapedLine};

pub use assets::{Assets, FileIcon, Icon, file_icon};
pub use context_menu::{ContextMenu, MenuDismissed, bind_keys as bind_context_menu_keys};
pub use list::ListNav;
pub use progress::{Tooltip, spinner};
pub use text_input::{TextInput, TextInputEvent, bind_keys as bind_text_input_keys};
pub use theme::{Theme, init_theme};
pub use themes::{Themes, themes_dir};

/// The character boundary nearest `x` in a shaped line. GPUI's `closest_index_for_x` compares each
/// glyph with the one before it, so past the start of the last glyph there's nothing left to
/// compare with and it always returns the end. This corrects that case.
pub fn closest_index(line: &ShapedLine, x: Pixels) -> usize {
    let index = line.closest_index_for_x(x);
    if index == line.len()
        && let Some((last, _)) = line.text.char_indices().next_back()
    {
        let start = line.x_for_index(last);
        if x - start < line.width() - x {
            return last;
        }
    }
    index
}
