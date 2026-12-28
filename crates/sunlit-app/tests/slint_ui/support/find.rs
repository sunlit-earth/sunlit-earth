//! Finding elements and where they are.

use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery};
use sunlit_earth::MainWindow;

/// The one element in the tree with this accessible label.
pub(crate) fn the_button(window: &MainWindow, label: &str) -> ElementHandle {
    let found: Vec<_> = ElementHandle::find_by_accessible_label(window, label).collect();
    assert_eq!(found.len(), 1, "expected exactly one '{label}'");
    found.into_iter().next().expect("one element")
}

/// Every element that is, or inherits, one of the panel's own components.
pub(crate) fn all_of(window: &MainWindow, component: &str) -> Vec<ElementHandle> {
    ElementQuery::from_root(window)
        .match_inherits(component)
        .find_all()
}

/// The one element with this id, which the panel always shows.
pub(crate) fn the_element(window: &MainWindow, id: &str) -> ElementHandle {
    let found: Vec<_> = ElementHandle::find_by_element_id(window, id).collect();
    assert_eq!(found.len(), 1, "expected exactly one '{id}'");
    found.into_iter().next().expect("one element")
}

/// A point inside an element, as fractions of its size from its top left.
pub(crate) fn point_in(element: &ElementHandle, fx: f32, fy: f32) -> slint::LogicalPosition {
    let at = element.absolute_position();
    let size = element.size();
    slint::LogicalPosition::new(at.x + size.width * fx, at.y + size.height * fy)
}

/// The one button labeled `label`.
pub(crate) fn the_labeled(window: &MainWindow, label: &str) -> ElementHandle {
    let found: Vec<_> = ElementHandle::find_by_accessible_label(window, label)
        .filter(|element| element.accessible_role() == Some(AccessibleRole::Button))
        .collect();
    assert_eq!(found.len(), 1, "expected exactly one '{label}'");
    found.into_iter().next().expect("one element")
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

/// The elements with this accessible label, however many there are.
pub(crate) fn labelled(window: &MainWindow, label: &str) -> Vec<ElementHandle> {
    ElementHandle::find_by_accessible_label(window, label).collect()
}

/// The texts on screen, by their accessible labels.
pub(crate) fn texts_on_screen(window: &MainWindow) -> Vec<String> {
    ElementQuery::from_root(window)
        .find_all()
        .into_iter()
        .filter_map(|element| element.accessible_label())
        .map(|label| label.to_string())
        .collect()
}

/// The one element with this accessible label and role.
pub(crate) fn the_labelled(
    window: &MainWindow,
    label: &str,
    role: AccessibleRole,
) -> ElementHandle {
    let found: Vec<_> = labelled(window, label)
        .into_iter()
        .filter(|element| element.accessible_role() == Some(role))
        .collect();
    assert_eq!(
        found.len(),
        1,
        "expected exactly one {role:?} labelled {label}"
    );
    found.into_iter().next().expect("one element")
}
