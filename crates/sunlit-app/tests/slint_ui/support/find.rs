//! Finding elements and where they are.

use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery, ElementRoot};

/// The one element of `found`, which `what` describes.
#[track_caller]
pub(crate) fn only(found: Vec<ElementHandle>, what: &str) -> ElementHandle {
    assert_eq!(found.len(), 1, "expected exactly one {what}");
    found.into_iter().next().expect("one element")
}

/// The elements with this id, however many there are.
pub(crate) fn elements(window: &impl ElementRoot, id: &str) -> Vec<ElementHandle> {
    ElementHandle::find_by_element_id(window, id).collect()
}

/// The one element with this id.
#[track_caller]
pub(crate) fn the_element(window: &impl ElementRoot, id: &str) -> ElementHandle {
    only(elements(window, id), &format!("'{id}'"))
}

/// Every element that is, or inherits, the component of this name.
pub(crate) fn all_of(window: &impl ElementRoot, component: &str) -> Vec<ElementHandle> {
    ElementQuery::from_root(window)
        .match_inherits(component)
        .find_all()
}

/// The elements with this accessible label, however many there are.
pub(crate) fn labeled(window: &impl ElementRoot, label: &str) -> Vec<ElementHandle> {
    ElementHandle::find_by_accessible_label(window, label).collect()
}

/// The one element with this accessible label, whatever its role.
#[track_caller]
pub(crate) fn the_labeled(window: &impl ElementRoot, label: &str) -> ElementHandle {
    only(labeled(window, label), &format!("'{label}'"))
}

/// The one element with this accessible label and role.
#[track_caller]
pub(crate) fn the_control(
    window: &impl ElementRoot,
    label: &str,
    role: AccessibleRole,
) -> ElementHandle {
    let found = labeled(window, label)
        .into_iter()
        .filter(|element| element.accessible_role() == Some(role))
        .collect();
    only(found, &format!("{role:?} '{label}'"))
}

/// The one button with this accessible label.
#[track_caller]
pub(crate) fn the_button(window: &impl ElementRoot, label: &str) -> ElementHandle {
    the_control(window, label, AccessibleRole::Button)
}

/// The texts on screen, by their accessible labels.
pub(crate) fn texts_on_screen(window: &impl ElementRoot) -> Vec<String> {
    ElementQuery::from_root(window)
        .find_all()
        .into_iter()
        .filter_map(|element| element.accessible_label())
        .map(|label| label.to_string())
        .collect()
}

/// A point inside an element, as fractions of its size from its top left.
pub(crate) fn point_in(element: &ElementHandle, fx: f32, fy: f32) -> slint::LogicalPosition {
    let at = element.absolute_position();
    let size = element.size();
    slint::LogicalPosition::new(at.x + size.width * fx, at.y + size.height * fy)
}

/// A ruler's dots from its left end.
pub(crate) fn ruler_dot_elements(ruler: &ElementHandle) -> Vec<ElementHandle> {
    let mut dots = ruler
        .query_descendants()
        .match_id("SpeedRuler::dot")
        .find_all();
    dots.sort_by(|a, b| a.absolute_position().x.total_cmp(&b.absolute_position().x));
    dots
}

/// The middle of dot `slot` of a ruler, counted from its left end.
pub(crate) fn ruler_dot(ruler: &ElementHandle, slot: usize) -> slint::LogicalPosition {
    point_in(&ruler_dot_elements(ruler)[slot], 0.5, 0.5)
}

/// The left, top, right and bottom edges of an element in the window.
pub(crate) fn edges(element: &ElementHandle) -> [f32; 4] {
    let at = element.absolute_position();
    let size = element.size();
    [at.x, at.y, at.x + size.width, at.y + size.height]
}
