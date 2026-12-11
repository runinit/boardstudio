use boardstudio_contracts::Vec2;

pub(crate) fn is_zero_f64(value: &f64) -> bool {
    *value == 0.0
}

pub(crate) fn is_zero_vec2(value: &Vec2) -> bool {
    *value == Vec2::default()
}

pub(crate) fn is_false(value: &bool) -> bool {
    !value
}

pub(crate) fn default_true() -> bool {
    true
}

pub(crate) fn is_true(value: &bool) -> bool {
    *value
}
