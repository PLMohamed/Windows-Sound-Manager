//! Design-system components.
//!
//! Views compose these instead of hand-rolling containers. Every component
//! takes the resolved [`crate::theme::Theme`] and exposes the same state
//! contract: default, hover, pressed, focused, selected where relevant, and
//! disabled. Keyboard activation is Enter and Space, the platform default on
//! Windows.

pub mod badge;
pub mod button;
pub mod card;
pub mod focus;
pub mod input;
pub mod message;
pub mod nav;
pub mod section_header;
pub mod slider;
pub mod status;
pub mod toolbar;
pub mod tooltip;

pub use badge::badge;
pub use button::{Size as ButtonSize, Variant as ButtonVariant, button};
pub use card::card;
pub use focus::FocusBank;
pub use input::input;
pub use message::{Kind as MessageKind, message};
pub use nav::nav_item;
pub use section_header::{page_header, section_header};
pub use slider::slider;
pub use status::{Tone as StatusTone, status};
pub use toolbar::toolbar;

use gpui::KeyDownEvent;

/// Whether a key event is the platform's "activate" gesture for a control.
///
/// Windows activates buttons with Enter or Space. Only the unmodified forms are
/// accepted so shortcuts such as Ctrl+Space keep their meaning.
pub fn is_activation(event: &KeyDownEvent) -> bool {
    let keystroke = &event.keystroke;

    if keystroke.modifiers.control
        || keystroke.modifiers.alt
        || keystroke.modifiers.platform
        || keystroke.modifiers.function
    {
        return false;
    }

    matches!(keystroke.key.as_str(), "enter" | "space" | " ")
}
