//! The settings panel's rows, their controls and their resets.

use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery};
use sunlit_earth::MainWindow;

pub(crate) fn is_reset_button(element: &ElementHandle) -> bool {
    element
        .accessible_label()
        .is_some_and(|label| label.starts_with("Reset "))
}

/// The accessible label of every reset button in the tree, which is every
/// reset the Advanced section shows: a button is in the tree only while its
/// value, its subsection or its group differs from the default.
pub(crate) fn resets_offered(window: &MainWindow) -> Vec<String> {
    let mut labels: Vec<String> = ElementQuery::from_root(window)
        .match_predicate(is_reset_button)
        .find_all()
        .iter()
        .filter_map(ElementHandle::accessible_label)
        .map(|label| label.to_string())
        .collect();
    labels.sort();
    labels
}

/// The Camera Position rows, which offer no reset however far they move.
pub(crate) const FIXED_ROWS: [&str; 3] = [
    "CameraPositionGroup::longitude-slider",
    "CameraPositionGroup::latitude-slider",
    "CameraPositionGroup::zoom-slider",
];

pub(crate) fn is_fixed(row: &ElementHandle) -> bool {
    row.id().is_some_and(|id| FIXED_ROWS.contains(&id.as_str()))
}

/// The swatch inside one `SettingColor`, which opens its picker and carries
/// its color as its accessible value.
pub(crate) fn swatch_of(row: &ElementHandle) -> ElementHandle {
    row.query_descendants()
        .match_accessible_role(AccessibleRole::Button)
        .match_predicate(|element| !is_reset_button(element))
        .find_first()
        .expect("a SettingColor holds a swatch")
}

/// The slider inside one `SettingRow`.
pub(crate) fn slider_of(row: &ElementHandle) -> ElementHandle {
    row.query_descendants()
        .match_accessible_role(AccessibleRole::Slider)
        .find_first()
        .expect("a SettingRow holds a slider")
}

pub(crate) fn accessible_number(element: &ElementHandle) -> f32 {
    element
        .accessible_value()
        .and_then(|value| value.parse().ok())
        .expect("a slider reports its value")
}

/// Move a slider the way a user does, through its accessibility action, to a
/// point well inside its own range and away from where it was.
///
/// The target is worked out from the range the slider reports rather than
/// from the field behind it, so this names no setting.
pub(crate) fn move_off_its_value(slider: &ElementHandle) {
    let minimum = slider
        .accessible_value_minimum()
        .expect("a slider has a minimum");
    let maximum = slider
        .accessible_value_maximum()
        .expect("a slider has a maximum");
    let before = accessible_number(slider);
    let target = [0.37, 0.63]
        .into_iter()
        .map(|fraction| minimum + (maximum - minimum) * fraction)
        .find(|target| (target - before).abs() > (maximum - minimum) * 0.05)
        .expect("one of two points a quarter of the range apart is away from the value");
    slider.set_accessible_value(target.to_string());
    let after = accessible_number(slider);
    assert!(
        (after - before).abs() > (maximum - minimum) * 0.05,
        "a slider from {minimum} to {maximum} stayed at {before}, asked for {target}"
    );
}

/// What an element of the Advanced section is, read off the component it is
/// an instance of.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Part {
    Group,
    Heading,
    Row,
}

pub(crate) fn part_of(element: &ElementHandle) -> Option<Part> {
    let names: Vec<_> = element
        .type_name()
        .into_iter()
        .chain(element.bases().into_iter().flatten())
        .collect();
    [
        ("SettingGroup", Part::Group),
        ("SettingHeading", Part::Heading),
        ("SettingRow", Part::Row),
        ("SettingColor", Part::Row),
    ]
    .into_iter()
    .find(|(name, _)| names.iter().any(|candidate| candidate == name))
    .map(|(_, part)| part)
}

/// The section's groups, headings and resettable rows in tree order, which is
/// the order the panel draws them in.
pub(crate) fn panel_parts(window: &MainWindow) -> Vec<(Part, ElementHandle)> {
    ElementQuery::from_root(window)
        .match_predicate(|element| part_of(element).is_some() && !is_fixed(element))
        .find_all()
        .into_iter()
        .filter_map(|element| part_of(&element).map(|part| (part, element)))
        .collect()
}
