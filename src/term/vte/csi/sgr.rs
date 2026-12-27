use crate::term::vte::{csi::params::CsiParams, handler::TermHandler, sgr};

pub fn select_graphic_rendition(handler: &mut TermHandler, params: &CsiParams<'_>) {
    sgr::apply(handler, params.params, params.subparams);
}
