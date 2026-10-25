use actions::workspace::{
    ActivateNextItem, ActivatePreviousItem, CloseActiveItem, CloseAllItems, CloseItemsToTheRight,
    CloseOtherItems, FocusExplorer, FocusHistory, FocusSavedQueries, FocusSearch, NewQuery,
    SignOut, ToggleCommandPalette, ToggleNotifications,
};
use gpui::{Action, App, InteractiveElement, Window};

fn ignore<A: Action>(_: &A, _: &mut Window, _: &mut App) {}

pub(crate) fn block_workspace_actions<E: InteractiveElement>(element: E) -> E {
    element
        .on_action(ignore::<NewQuery>)
        .on_action(ignore::<CloseActiveItem>)
        .on_action(ignore::<CloseOtherItems>)
        .on_action(ignore::<CloseItemsToTheRight>)
        .on_action(ignore::<CloseAllItems>)
        .on_action(ignore::<ActivateNextItem>)
        .on_action(ignore::<ActivatePreviousItem>)
        .on_action(ignore::<ToggleCommandPalette>)
        .on_action(ignore::<ToggleNotifications>)
        .on_action(ignore::<FocusExplorer>)
        .on_action(ignore::<FocusSearch>)
        .on_action(ignore::<FocusHistory>)
        .on_action(ignore::<FocusSavedQueries>)
        .on_action(ignore::<SignOut>)
}
