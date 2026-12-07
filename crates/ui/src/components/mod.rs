mod avatar;
mod button;
mod checkbox;
mod chip;
mod context_menu;
mod count_badge;
mod divider;
mod driver_mark;
mod empty_state;
mod icon;
mod icon_button;
mod kbd;
mod key_binding_text;
mod key_value_row;
mod label;
mod list_item;
mod popover;
mod progress_bar;
mod resize_handle;
mod section_header;
mod segmented_control;
mod select;
mod spinner;
mod status_dot;
mod switch;
mod tab;
mod tag;
mod text_input;
mod tooltip;
mod width_probe;

pub use avatar::Avatar;
pub use button::{Button, ButtonSize, ButtonStyle};
pub use checkbox::Checkbox;
pub use chip::Chip;
pub use context_menu::{
    CloseSubmenu, ContextMenu, ContextMenuBuilder, ContextMenuExt, ContextMenuItem, OpenSubmenu,
    deploy_context_menu,
};
pub use count_badge::CountBadge;
pub use divider::Divider;
pub use driver_mark::{DriverMark, DriverMarkSize};
pub use empty_state::EmptyState;
pub use icon::{Icon, IconName, IconSize};
pub use icon_button::IconButton;
pub use kbd::Kbd;
pub use key_binding_text::{action_key, is_shadowed, key_binding_text};
pub use key_value_row::KeyValueRow;
pub use label::{Label, LabelSize};
pub use list_item::ListItem;
pub use popover::Popover;
pub use progress_bar::ProgressBar;
pub use resize_handle::{DraggedResize, ResizeHandle};
pub use section_header::SectionHeader;
pub use segmented_control::SegmentedControl;
pub use select::{Select, SelectOption};
pub use spinner::Spinner;
pub use status_dot::StatusDot;
pub use switch::Switch;
pub use tab::Tab;
pub use tag::Tag;
pub use text_input::{TextInput, TextInputEvent, input_actions};
pub use tooltip::Tooltip;
pub use width_probe::WidthProbe;

pub(crate) const DISABLED_OPACITY: f32 = 0.45;

pub(crate) type ClickHandler =
    Box<dyn Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static>;
