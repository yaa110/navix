use crate::term::vte::{csi::params::CsiParams, handler::TermHandler};

pub fn select_graphic_rendition(handler: &mut TermHandler, params: &CsiParams) {
    crate::term::vte::sgr::apply(handler, &params.params, params.subparams);
}
