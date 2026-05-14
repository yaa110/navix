use serde::Deserialize;

#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
pub enum Kind {
    #[default]
    Config,
    Keymap,
    Theme,
}
