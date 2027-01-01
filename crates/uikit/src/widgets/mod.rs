//! The widgets. Each is a method of `Ui` when a line says it all, and a small builder ending in `.show(ui)` when there are choices.
mod button;
mod choice;
mod colour;
mod dropdown;
mod field;
mod hotkey;
mod orbit;
mod overlay;
mod scroll;
mod show;
mod slider;

pub use button::{Button, Kind};
pub use colour::{ColorPicker, eyedropper};
pub use dropdown::Dropdown;
pub use field::TextField;
pub use hotkey::{Hotkey, HotkeyBox};
pub use orbit::Orbit;
pub use overlay::{Menu, ModalOptions, PopupOptions, Question};
pub use show::{Thumb, NAME_WIDTH};
pub use slider::{Num, NumberField, Slider};
