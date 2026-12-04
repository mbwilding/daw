//! Defaults and skips shared by the saved types.

pub fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

pub fn one<T: From<u8>>() -> T {
    T::from(1)
}

pub fn is_one<T: From<u8> + PartialEq>(v: &T) -> bool {
    *v == T::from(1)
}

pub fn yes() -> bool {
    true
}

pub fn is_yes(v: &bool) -> bool {
    *v
}
